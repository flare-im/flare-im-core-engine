//! 链路状态机（§3.11）：会话里唯一能创建、关闭长连接的地方。
//!
//! 一个 actor、一条有界命令通道。所有「何时连、连哪里、失败后怎么办」都在这里串行决定：
//! 宿主的重连请求、网络变化、前后台、连接断开都只是送进来的命令或信号，不再有各自的重连路径
//! （以前的重连监视器、网络单飞重连、终止监视器里的重连分支并行时会出现两条连接、旧令牌复活连接）。
//!
//! 异步工作（装配目录、取令牌、建连、等补同步）放在单一的「进行中操作」槽里与命令并发等待，
//! 所以建连的 8 秒里也能立即响应断开、网络变化；换一个操作即取消上一个（丢弃 future 即取消竞速）。
//!
//! 设备状态也从这里报给服务端：前后台变化、后台展示方接上或卸下、每次建连之后各报一次。链路保留
//! 着的后台里报哪个状态，看本进程能不能自己提示（[`DeviceReach::background_state`]）。进后台后链路
//! 怎么办按平台分两种（[`BackgroundMode`]）：保留链路的平台照旧，其中手机断线后只自己重连有限的几轮；
//! 托管的平台（iOS）把提示交给推送通道后主动关掉链路，停在 [`LinkPhase::Parked`]，回到前台再连。
//! 托管交接放在另一个槽里与命令并发等待，用户中途回来即丢弃。
//!
//! 推送唤醒（[`LinkCommand::Wake`]）也只进这里：应用在后台、链路停着的时候，一条推送带来一段后台
//! 执行时间，就在这段时间里连上、补同步，时间到了回到原来的做法（托管的平台重新托管）。

use crate::domain::link::model::LinkSignal;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use flare_im_transport::client::link::{ConnectFailure, ConnectReport, DisconnectReason};
use rand::Rng;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::domain::SdkState;
use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{ConnectionEvent, EventBus, SdkEvent};
use crate::runtime::executor::BackgroundTask;
use crate::runtime::executor::delay;
use crate::runtime::executor::timeout;
use crate::runtime::executor::{spawn_background, spawn_background_task};

use super::connection::{ConnectionRuntime, now_ms};
use super::driver::{LinkDriver, LinkFuture, LinkUp, boxed};
use super::epoch::ConnectionEpoch;
use super::failover::{
    Backoff, FIRST_ROUND_JITTER_MS, LinkLoss, between, classify_loss, duration_ms,
    unattended_round_allowed,
};
use super::heartbeat_learning::{BeatOutcome, HeartbeatTrial};
use super::reach::{BackgroundMode, DeviceReach, ReachProfile};
use super::status::{
    ActionRequiredReason, ConnectionStatus, LinkFacts, LinkPhase, SwitchReason, project,
};
use super::token::{ConnectToken, LinkTokenSource};
use crate::domain::link::model::{DeviceLinkState, LinkHeartbeat, LinkTarget};

mod connect;

/// 命令通道容量：命令来自宿主 API（重连、网络、前后台），量小；满了说明 actor 卡住，调用方等待即可。
const COMMAND_CAPACITY: usize = 32;
/// 连接信号通道容量：每条连接至多一次断开，外加低频的 RTT 采样。
const SIGNAL_CAPACITY: usize = 32;
/// 在线时的例行检查：采样心跳 RTT、健康簿落盘、恢复切回判定。
const MAINTENANCE_INTERVAL_MS: i64 = 10_000;
/// 心跳往返超过它视为链路较差（只影响 `quality`，不显示横幅）。
const POOR_RTT_MS: u32 = 1_500;
/// 验活窗口之外再留的余量：窗口内没有判死就认为收到了 PONG。
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_GRACE_MS: i64 = 1_000;
/// 一次推送唤醒最长给多久：系统给的后台时间里最长的是 iOS 后台刷新任务（约 25 秒）。
const WAKE_BUDGET_CAP: Duration = Duration::from_secs(30);
/// 等托管交接收尾的总时限。交接本身每一步都有时限（冲刷 2 秒、等应答 1 秒、最后一批确认 0.5 秒），
/// 这里再兜底，加上关连接的时间。
const PARKING_SETTLE_CAP: Duration = Duration::from_secs(4);

/// 送给状态机的命令。
pub(crate) enum LinkCommand {
    Start {
        user_id: String,
        tokens: Arc<dyn LinkTokenSource>,
        reply: oneshot::Sender<Result<()>>,
    },
    Stop {
        reply: oneshot::Sender<bool>,
    },
    /// 横幅「立即重试」：重置退避，立即一轮。
    ReconnectNow,
    ProtocolModeChanged,
    ReplaceEndpoints {
        endpoints: CoreEndpoints,
        reply: oneshot::Sender<Result<EndpointUpdate>>,
    },
    Network {
        available: bool,
        /// 网络指纹变了（切了 Wi-Fi / 蜂窝）。
        changed: bool,
    },
    AppState {
        foreground: bool,
    },
    /// 后台展示方接上或卸下了：后台里报给服务端的状态随之变（`STANDBY` / `DEFERRED`）。
    DeviceStateChanged,
    /// 唤醒：应用在后台、链路停着（托管、空闲、后台重连预算用完）时立即连上并补同步，`budget`
    /// 用完后回到原来的做法。已有一次唤醒在跑时并入它。`done` 在链路补完同步时收到 `true`，唤醒
    /// 没起来或没等到就结束时收到 `false`。
    Wake {
        budget: Duration,
        source: WakeSource,
        done: Option<oneshot::Sender<bool>>,
    },
    /// 提前结束进行中的唤醒（后台刷新做完了）：应用还在后台时回到原来的做法（托管的平台重新托管）。
    EndWake,
    /// 进后台引起的托管交接收尾（交接完并关掉连接、被放弃，或根本没有交接）时答复。
    ParkingSettled {
        reply: oneshot::Sender<()>,
    },
}

/// 唤醒从哪里来：只影响日志，做法相同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WakeSource {
    /// 一条带后台执行时间的远程推送（FCM 高优先级数据消息、iOS 静默推送）。
    Push,
    /// 平台给的后台刷新（iOS BGAppRefreshTask）。
    BackgroundRefresh,
}

impl WakeSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::BackgroundRefresh => "backgroundRefresh",
        }
    }
}

/// 监听器持有的信号出口：发送永不阻塞传输层的读循环。
#[derive(Clone)]
pub(crate) struct LinkSignals {
    tx: mpsc::Sender<LinkSignal>,
    epoch: ConnectionEpoch,
}

impl LinkSignals {
    pub fn epoch(&self) -> &ConnectionEpoch {
        &self.epoch
    }

    /// 发一个信号。通道满时转到后台任务排队，绝不在传输层的读循环里等：
    /// 关旧连接时传输层会等读循环收尾，而读循环若卡在这里等状态机，状态机又在等关连接，就互相等死。
    pub fn send(&self, signal: LinkSignal) {
        if let Err(mpsc::error::TrySendError::Full(signal)) = self.tx.try_send(signal) {
            let tx = self.tx.clone();
            spawn_background(async move {
                let _ = tx.send(signal).await;
            });
        }
    }
}

impl crate::domain::link::port::LinkSignalSink for LinkSignals {
    fn is_current(&self, epoch: u64) -> bool {
        self.epoch().is_current(epoch)
    }

    fn send(&self, signal: LinkSignal) {
        LinkSignals::send(self, signal);
    }
}

/// actor 的任务；最后一个持有者释放时中止。
struct WorkerGuard(BackgroundTask);

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// 状态机句柄。
#[derive(Clone)]
pub(crate) struct LinkHandle {
    commands: mpsc::Sender<LinkCommand>,
    signals: LinkSignals,
    status: Arc<ArcSwap<ConnectionStatus>>,
    /// Shared endpoint, network and transport settings.
    connection: Arc<ConnectionRuntime>,
    /// 这个平台进后台就托管：进后台的调用方要等交接收尾（见 [`Self::parking_settled`]）。
    parks: bool,
    _worker: Arc<WorkerGuard>,
}

mod handle;

/// 进行中的异步操作的结果。
enum OpResult {
    Token(ConnectToken),
    Renewed(ConnectToken),
    Opened {
        epoch: u64,
        target: LinkTarget,
        // 建连报告比其它结果大一个数量级：装箱，免得每次唤醒都搬一个大枚举。
        result: Box<std::result::Result<ConnectReport, ConnectFailure>>,
    },
    Synced {
        epoch: u64,
    },
}

/// 一次托管交接的结果：交接的是哪条连接，服务端有没有在时限内应答。
struct HandOver {
    epoch: u64,
    acked: bool,
}

struct Session {
    user_id: String,
    tokens: Arc<dyn LinkTokenSource>,
    start_reply: Option<oneshot::Sender<Result<()>>>,
    online_once: bool,
    /// 本次恢复里是否已因鉴权被拒续期过：只续期一次，再被拒即终止。上线后清零。
    auth_renewed: bool,
}

struct LiveLink {
    epoch: u64,
    /// 已收到 CONNECT_ACK 但补同步未完成。
    syncing: bool,
}

struct Round {
    token: Option<String>,
    attempted: bool,
    last_error: Option<CoreSdkError>,
}

struct Supervisor {
    driver: Arc<dyn LinkDriver>,
    connection: Arc<ConnectionRuntime>,
    bus: EventBus,
    status: Arc<ArcSwap<ConnectionStatus>>,
    epoch: ConnectionEpoch,
    commands: mpsc::Receiver<LinkCommand>,
    signals: mpsc::Receiver<LinkSignal>,
    signal_tx: mpsc::Sender<LinkSignal>,

    phase: LinkPhase,
    facts: LinkFacts,
    session: Option<Session>,
    // Retain the last loss time for receipt replay when this account explicitly connects again.
    stopped_user: Option<String>,
    live: Option<LiveLink>,
    round: Option<Round>,
    op: Option<LinkFuture<OpResult>>,
    /// 进行中的托管交接。与 `op` 分开：交接期间连接还在用，补同步的等待照常收尾；用户回到前台时
    /// 丢弃它即取消交接。
    hand_over: Option<LinkFuture<HandOver>>,
    timer: Option<(i64, LinkFuture<()>)>,
    retry_at: Option<i64>,
    degraded_until: Option<i64>,
    degraded_by_rtt: bool,
    /// 验活通过后要恢复发件箱（挂起期间连接没断）。
    resume_after_probe: bool,
    next_maintenance: Option<i64>,
    backoff: Backoff,
    failed_rounds: u32,
    foreground: bool,
    /// 这个平台的可达特征：进后台后链路的做法，后台重连受不受预算约束。
    profile: ReachProfile,
    /// 引擎的设备可达状态：这里只读后台里该报哪个状态（随后台展示方接没接上而变）。
    reach: Arc<DeviceReach>,
    /// 应用在后台期间已经发起的建连轮数；连上、回到前台、网络恢复、显式重连时清零。
    background_rounds: u32,
    /// 进行中的推送唤醒到期的时刻；没有唤醒在跑时为空。
    wake_until: Option<i64>,
    /// 等唤醒结果的调用方（后台刷新）：链路补完同步时答 `true`，唤醒结束、停靠、终止时答 `false`。
    wake_waiters: Vec<oneshot::Sender<bool>>,
    /// 按网络学到的后台心跳间隔（只在保留链路的手机上起作用）。
    heartbeat: HeartbeatTrial,
    /// 等托管交接收尾的调用方（进后台的 `setAppState`）。交接不在进行时即答复。
    parking_waiters: Vec<oneshot::Sender<()>>,
    network_available: bool,
    link_lost_at: Option<i64>,
    last_rtt: Option<Duration>,
    published: Option<ConnectionStatus>,
    /// 发件箱在链路断开期间收到新消息时通知这里（见 [`Self::on_outbox_waiting`]）。
    outbox_waiting: Arc<Notify>,
}

enum Wake {
    Command(Option<LinkCommand>),
    Signal(Option<LinkSignal>),
    Op(OpResult),
    HandedOver(HandOver),
    Timer,
    OutboxWaiting,
}

/// 等槽里的操作完成并取出结果；槽空时永远不就绪。
async fn poll_slot<T>(slot: &mut Option<LinkFuture<T>>) -> T {
    match slot.as_mut() {
        Some(future) => {
            let result = future.await;
            *slot = None;
            result
        }
        None => std::future::pending().await,
    }
}

async fn poll_timer(slot: &mut Option<(i64, LinkFuture<()>)>) {
    match slot.as_mut() {
        Some((_, future)) => {
            future.await;
            *slot = None;
        }
        None => std::future::pending().await,
    }
}

fn unit() -> f64 {
    rand::thread_rng().r#gen::<f64>()
}

fn action_error(reason: ActionRequiredReason) -> CoreSdkError {
    let (code, message) = match reason {
        ActionRequiredReason::Kicked => (
            ErrorCode::AuthenticationExpired,
            "signed in on another device; sign in again to continue",
        ),
        ActionRequiredReason::Expired => (
            ErrorCode::AuthenticationFailed,
            "the connect token was rejected and could not be renewed",
        ),
        ActionRequiredReason::UpgradeRequired => (
            ErrorCode::UpgradeRequired,
            "the server requires a newer app build",
        ),
        ActionRequiredReason::AppUnavailable => {
            (ErrorCode::PermissionDenied, crate::error::APP_UNAVAILABLE)
        }
    };
    CoreSdkError::localized(code, message)
}

mod parking;
mod signals;

impl Supervisor {
    async fn run(mut self) {
        loop {
            self.arm_timer();
            let wake = tokio::select! {
                command = self.commands.recv() => Wake::Command(command),
                signal = self.signals.recv() => Wake::Signal(signal),
                result = poll_slot(&mut self.op) => Wake::Op(result),
                handed_over = poll_slot(&mut self.hand_over) => Wake::HandedOver(handed_over),
                () = poll_timer(&mut self.timer) => Wake::Timer,
                () = self.outbox_waiting.notified() => Wake::OutboxWaiting,
            };
            match wake {
                Wake::Command(None) => break,
                Wake::Command(Some(command)) => self.on_command(command).await,
                Wake::Signal(Some(signal)) => self.on_signal(signal).await,
                Wake::Signal(None) => {}
                Wake::Op(result) => self.on_op(result).await,
                Wake::HandedOver(handed_over) => self.on_handed_over(handed_over).await,
                Wake::Timer => self.on_timer().await,
                Wake::OutboxWaiting => self.on_outbox_waiting(),
            }
            #[cfg(not(target_arch = "wasm32"))]
            self.connection.heartbeat_learning.persist_pending().await;
            // 托管交接不在进行（交接完并关掉了连接、被放弃，或根本没有）：等它收尾的调用方可以返回了。
            if self.hand_over.is_none() {
                for waiter in self.parking_waiters.drain(..) {
                    let _ = waiter.send(());
                }
            }
        }
        // 所有句柄都已释放：会话没了，收尾关掉连接。
        self.epoch.advance();
        self.driver.close().await;
        tracing::debug!("link supervisor stopped");
    }

    // ---------------------------------------------------------------- 状态与事件

    fn set_phase(&mut self, phase: LinkPhase) {
        self.phase = phase;
        self.publish();
    }

    fn publish(&mut self) {
        let mut status = project(self.phase, &self.facts);
        status.endpoint_revision = self.connection.endpoint_revision();
        if self.published.as_ref() == Some(&status) {
            return;
        }
        tracing::debug!(
            phase = status.phase.as_str(),
            attempt = status.attempt,
            "connection status"
        );
        self.status.store(Arc::new(status.clone()));
        self.published = Some(status.clone());
        self.bus
            .publish(SdkEvent::Connection(ConnectionEvent::Status(status)));
    }

    fn answer_start(&mut self, result: Result<()>) {
        if let Some(reply) = self
            .session
            .as_mut()
            .and_then(|session| session.start_reply.take())
        {
            let _ = reply.send(result);
        }
    }

    fn arm_timer(&mut self) {
        let next = [
            self.retry_at,
            self.degraded_until,
            self.next_maintenance,
            self.wake_until,
        ]
        .into_iter()
        .flatten()
        .min();
        match next {
            None => self.timer = None,
            Some(at) => {
                if self.timer.as_ref().map(|(armed, _)| *armed) != Some(at) {
                    let wait = (at - now_ms()).max(0) as u64;
                    self.timer = Some((at, boxed(delay(Duration::from_millis(wait)))));
                }
            }
        }
    }

    // ---------------------------------------------------------------- 命令

    async fn on_command(&mut self, command: LinkCommand) {
        match command {
            LinkCommand::Start {
                user_id,
                tokens,
                reply,
            } => self.on_start(user_id, tokens, reply).await,
            LinkCommand::Stop { reply } => {
                let stopped = self.stop_session().await;
                let _ = reply.send(stopped);
            }
            LinkCommand::ReconnectNow => {
                if self.session.is_none() {
                    return;
                }

                match self.phase {
                    // 显式的重连请求也把已托管的链路连回来（应用还在后台时按 STANDBY 建连）。
                    LinkPhase::Backoff
                    | LinkPhase::Recovering
                    | LinkPhase::Suspended
                    | LinkPhase::Parked => {
                        self.backoff.reset();
                        self.failed_rounds = 0;
                        self.background_rounds = 0;
                        self.begin_round();
                    }
                    // 已在连接、已在线或已终止（只能由重新登录离开）：不打断。
                    _ => {}
                }
            }
            LinkCommand::ProtocolModeChanged => {
                if self.session.is_some()
                    && self.network_available
                    && !matches!(self.phase, LinkPhase::Terminated | LinkPhase::Parked)
                {
                    self.backoff.reset();
                    self.failed_rounds = 0;
                    self.reconnect_transport().await;
                }
            }
            LinkCommand::ReplaceEndpoints { endpoints, reply } => {
                let result = self.apply_endpoints(endpoints).await;
                let _ = reply.send(result);
            }
            LinkCommand::Network { available, changed } => {
                self.on_network(available, changed).await;
            }
            LinkCommand::AppState { foreground } => self.on_app_state(foreground).await,
            LinkCommand::DeviceStateChanged => {
                // 前台总是 ACTIVE，与展示方无关；交接中的连接马上要关，再报别的状态会把托管作废。
                if self.live.is_some() && !self.foreground && self.hand_over.is_none() {
                    self.driver.report_device_state(self.device_state());
                }
            }
            LinkCommand::Wake {
                budget,
                source,
                done,
            } => self.on_wake(budget, source, done),
            LinkCommand::EndWake => {
                // 做完了：不等预算到期，回到原来的做法。
                self.wake_until = None;
                self.end_wake().await;
            }
            // 交接还在进行就等它收尾（见 `run`），否则这一轮就答复。
            LinkCommand::ParkingSettled { reply } => self.parking_waiters.push(reply),
        }
    }

    async fn on_start(
        &mut self,
        user_id: String,
        tokens: Arc<dyn LinkTokenSource>,
        reply: oneshot::Sender<Result<()>>,
    ) {
        if let Err(error) = self.connection.endpoint_store() {
            let _ = reply.send(Err(error));
            return;
        }
        let same_session = self.phase != LinkPhase::Terminated
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.user_id == user_id);
        if same_session {
            // 同一用户已在会话中：在线就直接答复，否则等这一轮的结果（停在退避里的立即重试）。
            let online = matches!(
                self.phase,
                LinkPhase::Syncing | LinkPhase::Ready | LinkPhase::Degraded
            );
            if let Some(session) = self.session.as_mut() {
                session.tokens = tokens;
                if online {
                    let _ = reply.send(Ok(()));
                } else if let Some(previous) = session.start_reply.replace(reply) {
                    let _ = previous.send(Err(CoreSdkError::localized(
                        ErrorCode::ConnectionReconnecting,
                        "superseded by a newer connect request",
                    )));
                }
            }
            if !online
                && matches!(
                    self.phase,
                    LinkPhase::Backoff
                        | LinkPhase::Recovering
                        | LinkPhase::Idle
                        | LinkPhase::Parked
                )
            {
                self.backoff.reset();
                self.failed_rounds = 0;
                self.background_rounds = 0;
                self.begin_round();
            }
            return;
        }
        if self.session.is_some() {
            self.stop_session().await;
        }
        let online_once = self.stopped_user.take().as_deref() == Some(user_id.as_str());
        if !online_once {
            self.link_lost_at = None;
        }
        self.session = Some(Session {
            user_id,
            tokens,
            start_reply: Some(reply),
            online_once,
            auth_renewed: false,
        });
        self.facts = LinkFacts {
            development_mode: self.connection.development_mode(),
            ..LinkFacts::default()
        };
        self.backoff.reset();
        self.failed_rounds = 0;
        self.background_rounds = 0;
        self.wake_until = None;
        if !self.network_available {
            // 没网：会话照常开始，等网络回来再连；登录成功，状态是 waitingForNetwork。
            tracing::info!("the device has no network; the session waits for it");
            self.answer_start(Ok(()));
            self.set_phase(LinkPhase::Suspended);
            return;
        }
        self.begin_round();
    }

    async fn stop_session(&mut self) -> bool {
        let Some(session) = self.session.take() else {
            return false;
        };
        self.epoch.advance();
        self.op = None;
        self.hand_over = None;
        self.wake_until = None;
        self.answer_wake(false);
        self.heartbeat.clear();
        self.round = None;
        self.retry_at = None;
        self.degraded_until = None;
        self.degraded_by_rtt = false;
        self.resume_after_probe = false;
        self.next_maintenance = None;
        if self.live.take().is_some() {
            self.link_lost_at = Some(now_ms());
        }
        self.stopped_user = session.online_once.then_some(session.user_id);
        if let Some(reply) = session.start_reply {
            let _ = reply.send(Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "the link was disconnected",
            )));
        }
        if !self.bus.lifetime().retired() {
            self.driver.link_down().await;
        }
        self.driver.close().await;
        self.driver.stop().await;

        self.facts = LinkFacts {
            development_mode: self.connection.development_mode(),
            ..LinkFacts::default()
        };
        self.set_phase(LinkPhase::Idle);
        true
    }

    async fn on_network(&mut self, available: bool, changed: bool) {
        self.network_available = available;
        if self.session.is_none() || self.phase == LinkPhase::Terminated {
            return;
        }
        if self.phase == LinkPhase::Parked {
            // 已托管：网络变化不动链路，只记下可用性，回到前台时按它决定是连还是等网络。
            return;
        }
        if !available {
            // 停止一切尝试；连接若还在就留着（网络可能只是抖了一下），恢复后先验活。
            self.round = None;
            self.retry_at = None;
            if self.live.is_none() {
                self.op = None;
            }

            self.driver.link_down().await;
            self.set_phase(LinkPhase::Suspended);
            return;
        }
        if changed
            && self.live.is_some()
            && self.learns_heartbeat()
            && let Some(heartbeat) = self.heartbeat.on_network(
                &self.connection.heartbeat_learning,
                self.connection.net(),
                now_ms(),
            )
        {
            // 连接还在、换了网：后台间隔换成新网络学到的值。
            self.retune_heartbeat(heartbeat);
        }
        if let Some(live) = self.live.as_ref() {
            let was_suspended = self.phase == LinkPhase::Suspended;
            self.driver.probe();
            let window = i64::from(duration_ms(PROBE_TIMEOUT));
            self.degraded_until = Some(now_ms() + window + PROBE_GRACE_MS);
            self.degraded_by_rtt = false;
            self.resume_after_probe |= was_suspended;
            if !live.syncing {
                self.set_phase(LinkPhase::Degraded);
            }
            return;
        }
        if matches!(
            self.phase,
            LinkPhase::Suspended | LinkPhase::Backoff | LinkPhase::Recovering
        ) {
            self.backoff.reset();
            self.failed_rounds = 0;
            self.background_rounds = 0;
            self.begin_round();
        }
    }

    async fn on_timer(&mut self) {
        let now = now_ms();
        if self.degraded_until.is_some_and(|at| at <= now) {
            // 验活窗口过去仍没判死：连接健康。挂起期间暂停的发件箱此时恢复。
            self.degraded_until = None;
            // 验活窗口里又断网了：留着标记，等网络回来的下一次验活。
            if self.resume_after_probe && self.network_available {
                self.resume_after_probe = false;
                // 恢复只放开发件箱、补一次不抢占的同步，不等同步收尾。
                drop(self.driver.link_up(LinkUp::Resumed).await);
            }
            if self.phase == LinkPhase::Degraded && !self.degraded_by_rtt {
                self.set_phase(LinkPhase::Ready);
            }
        }
        if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
            if self.network_available && self.session.is_some() {
                self.begin_round();
            }
        }
        if self.next_maintenance.is_some_and(|at| at <= now) {
            self.next_maintenance = None;
            self.maintenance(now).await;
        }
        if self.wake_until.is_some_and(|at| at <= now) {
            self.wake_until = None;
            // 预算用完还没补完同步：等的一方不再等。
            self.answer_wake(false);
            self.end_wake().await;
        }
    }

    async fn maintenance(&mut self, now: i64) {
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let epoch = live.epoch;
        self.next_maintenance = Some(now + MAINTENANCE_INTERVAL_MS);
        // 采样心跳 RTT：取样要拿客户端锁（发送等回执时会被占着），放到后台，结果经信号回来。
        let driver = self.driver.clone();
        let tx = self.signal_tx.clone();
        spawn_background(async move {
            if let Some(rtt) = driver.heartbeat_round_trip().await {
                let _ = tx.try_send(LinkSignal::RoundTrip { epoch, rtt });
            }
        });
    }

    async fn reconnect_transport(&mut self) {
        if self.hand_over.is_some() {
            return;
        }
        self.epoch.advance();
        self.link_lost_at = self.live.take().map(|_| now_ms());
        self.driver.link_down().await;
        self.driver.close().await;
        self.degraded_until = None;
        self.next_maintenance = None;
        self.resume_after_probe = false;
        self.facts.switch_reason = Some(SwitchReason::Manual);
        self.begin_round();
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/link/supervisor/tests.rs"]
mod tests;
