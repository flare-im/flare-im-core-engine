//! 可靠队列 Actor — 单任务循环：enqueue / ack / timeout → 转移

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use flare_proto::common::SendAck;
use rand::Rng;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{debug, warn};

use crate::domain::config::model::defaults::{
    RELIABLE_QUEUE_MAX_IN_FLIGHT, RELIABLE_QUEUE_MAX_RETRIES, RELIABLE_QUEUE_TIMEOUT_SECS,
};
use crate::domain::message::model::{MessageLocalState, MessageStatus};
use crate::domain::{
    ConversationStore, DeliveryLocalSnapshot, InFlightReconcileDecision, MessageDeliveryService,
    MessageStore, PendingDispatchDecision, PendingSendReader, PendingSendVo, PendingSendWriter,
    REASON_ORPHAN_RECOVERED, RetryDecision,
};
use crate::domain::{IMMessage, ReliableSendQueuePort};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{EventBus, MessageEvent, SdkEvent};
use crate::extension::metrics::{MetricLabel, MetricsRecorder};
use crate::infrastructure::protocol::PacketSender;
use crate::runtime::executor::delay;
use crate::runtime::executor::now_millis;
use crate::runtime::executor::spawn_background_task;
use crate::runtime::executor::{deadline_after, is_deadline_elapsed};
use crate::runtime::link::probe::LinkProbe;
use crate::runtime::session::CurrentUserIdStore;

/// 写出队列满时告警的最短间隔：写出任务卡住时每一轮派发都会碰到。
const WRITER_FULL_WARN_INTERVAL_MS: u64 = 30_000;
const ADAPTIVE_INITIAL_MAX_IN_FLIGHT: usize = 4;
const ADAPTIVE_MIN_IN_FLIGHT: usize = 1;

/// 帧交给传输层后这么久还没等到 SendAck，就怀疑连接已经半开，请求一次验活。
///
/// 正常往返（含服务端落库回执）远小于它；验活本身只是一枚 ping，代价很小，所以宁早勿晚：
/// 有发送时发现半开连接的上限是它加上验活窗口（接入策略 `probeWakeTimeoutMs`，缺省 5 s），
/// 合计约 6.5 s，在「有用户操作时 ≤ 8 s」之内。到点即查（不等一秒一次的例行检查）。
/// 连接健康而回执慢于它时只多一枚 ping（且 30 s 内只验一次），不会断开连接。
const SEND_STALL_PROBE_AFTER: Duration = Duration::from_millis(1_500);
/// 两次验活至少相隔这么久：一批消息同时卡住只验一次，连接健康而服务端慢时也不会每条都验。
/// 换了新连接（[`recover_pending_for_current_user`]）立即解除。
const SEND_STALL_PROBE_MIN_INTERVAL: Duration = Duration::from_secs(30);

/// 「发出去迟迟没回执」触发验活的去抖状态。
#[derive(Debug, Default)]
struct SendStallProbeGate {
    /// 只看这之后发出的尝试：更早的帧要么走的是旧连接，要么已被上一次验活覆盖，
    /// 它们没回执说明不了当前连接的死活。
    since_ms: u64,
    last_probe_ms: Option<u64>,
}

impl SendStallProbeGate {
    fn should_probe(&self, now_ms: u64, sent_at_ms: impl IntoIterator<Item = u64>) -> bool {
        if let Some(last) = self.last_probe_ms
            && now_ms.saturating_sub(last) < SEND_STALL_PROBE_MIN_INTERVAL.as_millis() as u64
        {
            return false;
        }
        let stall_ms = SEND_STALL_PROBE_AFTER.as_millis() as u64;
        sent_at_ms
            .into_iter()
            .any(|sent| sent >= self.since_ms && now_ms.saturating_sub(sent) >= stall_ms)
    }

    /// 下一次可能要验活的时刻：最早一条还算数的未回执尝试满 [`SEND_STALL_PROBE_AFTER`]，且已过去抖间隔。
    /// 没有这样的尝试时为 `None`。与 [`Self::should_probe`] 同一判据：到了这一刻它就返回 `true`。
    fn next_due_ms(&self, sent_at_ms: impl IntoIterator<Item = u64>) -> Option<u64> {
        let earliest = sent_at_ms
            .into_iter()
            .filter(|sent| *sent >= self.since_ms)
            .min()?;
        let due = earliest.saturating_add(SEND_STALL_PROBE_AFTER.as_millis() as u64);
        Some(match self.last_probe_ms {
            Some(last) => {
                due.max(last.saturating_add(SEND_STALL_PROBE_MIN_INTERVAL.as_millis() as u64))
            }
            None => due,
        })
    }

    fn record_probe(&mut self, now_ms: u64) {
        self.last_probe_ms = Some(now_ms);
        self.since_ms = now_ms;
    }

    /// 新连接建立：旧连接上的尝试不再作数，去抖窗口清零。
    fn on_new_connection(&mut self, now_ms: u64) {
        self.last_probe_ms = None;
        self.since_ms = now_ms;
    }
}

/// 队列命令（仅通过此与队列通信）
#[derive(Debug)]
enum QueueCommand {
    /// 入队发送（SDK 内部统一 IMMessage）
    Enqueue {
        message: Box<IMMessage>,
        resp: oneshot::Sender<Result<()>>,
    },
    /// 收到 SendAck（由外部收到下行后注入）
    AckReceived(Box<SendAck>),
    /// 异步发送尝试完成；结果回流到 actor,由 actor 统一处理重试/失败状态。
    SendAttemptFinished {
        entry: Box<PendingSendVo>,
        retries: u32,
        result: Result<()>,
    },
    /// 登录时清空队列（包含 in_flight + pending），并将本地消息收敛为 failed
    ResetPendingOnLogin {
        resp: oneshot::Sender<Result<Vec<String>>>,
    },
    /// 链路不可用（判死、切换线路、无网络）：暂停派发，冻结在途与等待持久化回执的超时计时。
    Pause { resp: oneshot::Sender<()> },
    /// 链路恢复：解除暂停，做自愈扫描并立即派发。`resend_in_flight` 为新连接时在途条目以原
    /// `client_msg_id` 立即重发（服务端幂等返回原结果）；连接没断时只解冻计时。
    Resume {
        resend_in_flight: bool,
        resp: oneshot::Sender<Result<Vec<String>>>,
    },
    /// 同一用户重新 prepare：创建时间早于 `max_age_ms` 的待发标为失败（避免几天前的消息突然发出），
    /// 其余原样保留，等链路上线后继续发送。
    ExpireStalePending {
        max_age_ms: u64,
        resp: oneshot::Sender<Result<Vec<String>>>,
    },
    /// 暂时性拒绝的退避到期，该条消息可以重发了（`retries` 用来识别过期的到期通知）。
    RetryBackoffElapsed { client_msg_id: String, retries: u32 },
    /// 问当前在途的条数（帧已派发、还在等 SendAck）。
    InFlight { resp: oneshot::Sender<usize> },
    /// Answered once every command sent before it has been handled: the actor handles commands
    /// one at a time, in the order they were sent. Lets tests wait for the queue, not the clock.
    #[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
    Handled(oneshot::Sender<()>),
}

/// 可靠发送队列句柄（发命令 + 持有 actor 所需依赖）
pub struct ReliableSendQueue {
    tx: mpsc::Sender<QueueCommand>,
    worker: crate::runtime::executor::BackgroundTask,
    /// 写出任务（[`run_writer`]）：帧按派发顺序一条条写到连接上。
    writer: crate::runtime::executor::BackgroundTask,
}

pub struct ReliableSendQueueConfig {
    pub outgoing: Arc<dyn crate::domain::OutgoingSendStore>,
    pub pending_reader: Arc<dyn PendingSendReader>,
    pub pending_writer: Arc<dyn PendingSendWriter>,
    pub sender: Arc<PacketSender>,
    pub message_store: Arc<dyn MessageStore>,
    pub current_user_id: CurrentUserIdStore,
    pub bus: EventBus,
    pub timeout_secs: Option<u64>,
    pub max_retries: Option<u32>,
    pub max_in_flight: Option<usize>,
    pub metrics: MetricsRecorder,
    /// 以暂停态启动：引擎的队列在链路上线（`resume`）之前不派发，没有连接时发出去只会白白耗掉重试。
    pub start_paused: bool,
}

struct QueueState {
    outgoing: Arc<dyn crate::domain::OutgoingSendStore>,
    pending_reader: Arc<dyn PendingSendReader>,
    pending_writer: Arc<dyn PendingSendWriter>,
    command_tx: mpsc::Sender<QueueCommand>,
    sender: Arc<PacketSender>,
    message_store: Arc<dyn MessageStore>,
    current_user_id: CurrentUserIdStore,
    bus: EventBus,
    timeout_duration: Duration,
    max_retries: u32,
    max_in_flight: usize,
    adaptive_window: AdaptiveInFlightWindow,
    /// 当前在途消息；ACK 按 client_msg_id 精确收敛。
    in_flight: HashMap<String, InFlightSend>,
    /// 已被服务端接收但尚未持久化确认的消息；释放发送窗口，但保留 pending 以便恢复。
    awaiting_durable: HashMap<String, AwaitingDurableAck>,
    /// client_msg_id -> 已重试次数
    retry_count: HashMap<String, u32>,
    /// 被服务端暂时性拒绝、正在退避等待重发的消息：client_msg_id -> 排定重发时的重试次数。
    /// 退避期间不占发送窗口，也不会被 `try_send_next` 提前捡起。
    retry_backoff: HashMap<String, u32>,
    /// Server or local terminal outcomes awaiting storage. Exclude these IDs from network retries.
    pending_commits: HashMap<String, (IMMessage, Vec<SdkEvent>)>,
    metrics: MetricsRecorder,
    link_probe: Option<Arc<dyn LinkProbe>>,
    stall_probe_gate: SendStallProbeGate,
    /// 暂停的起点（链路不可用）。暂停期间不派发、超时计时冻结，恢复时按暂停时长顺延。
    paused_since_ms: Option<u64>,
    /// 最近一次入队的时刻（毫秒）。入队时刻也是待发队列的排序键：同一毫秒里连发的几条也要按入队
    /// 先后发出，所以每次入队取 `max(now, last + 1)`，严格递增；启动与恢复时从已持久化的待发续上。
    last_enqueued_at_ms: u64,
    /// 写出队列：派发出的帧交给唯一的写出任务，按派发顺序写完一条再写下一条。在途窗口只决定能同时
    /// 等多少条的回执；各自起任务去写会在连接锁上互相抢，相邻两条到服务端就会互换。
    writer_tx: mpsc::Sender<SendJob>,
    /// 上次告警写出队列满的时刻，见 [`note_writer_full`]。
    writer_full_warned_at_ms: u64,
    /// 派发代号：新连接上整体重发、登录清空时加一。写出任务丢掉旧代号的帧、放弃正在写的那条，
    /// 免得旧连接上派发的帧插到新连接按序重发的前面。
    dispatch_generation: watch::Sender<u64>,
}

/// 交给写出任务的一次发送尝试。
struct SendJob {
    entry: PendingSendVo,
    retries: u32,
    generation: u64,
}

struct InFlightSend {
    entry: PendingSendVo,
    deadline_ms: u64,
    /// 本次尝试交给传输层（或收到服务端非终态回执）的时刻，判断「发出后多久没回执」用。
    sent_at_ms: u64,
    /// 上一次发送尝试没能把帧交出去（未连接、写失败、发送超时）。连接恢复（
    /// [`recover_pending_for_current_user`]）时立即重发，不必等到 `deadline_ms`：长连接断开后
    /// 发送直接失败，不再由传输层自己重连，重连只走会话的重连监视器。
    send_failed: bool,
}

struct AwaitingDurableAck {
    entry: PendingSendVo,
    deadline_ms: u64,
}

#[derive(Debug, Clone)]
struct AdaptiveInFlightWindow {
    current: usize,
    max: usize,
    consecutive_successes: usize,
}

impl AdaptiveInFlightWindow {
    fn new(max: usize) -> Self {
        let max = max.max(ADAPTIVE_MIN_IN_FLIGHT);
        Self {
            current: max.clamp(ADAPTIVE_MIN_IN_FLIGHT, ADAPTIVE_INITIAL_MAX_IN_FLIGHT),
            max,
            consecutive_successes: 0,
        }
    }

    fn current(&self) -> usize {
        self.current
    }

    fn note_success(&mut self) -> bool {
        if self.current >= self.max {
            self.consecutive_successes = 0;
            return false;
        }
        self.consecutive_successes = self.consecutive_successes.saturating_add(1);
        if self.consecutive_successes < self.current {
            return false;
        }
        self.current = (self.current + 1).min(self.max);
        self.consecutive_successes = 0;
        true
    }

    fn note_congestion(&mut self) -> bool {
        self.consecutive_successes = 0;
        let next = (self.current / 2).max(ADAPTIVE_MIN_IN_FLIGHT);
        if next == self.current {
            return false;
        }
        self.current = next;
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AckApplyResult {
    Terminal,
    KeepInFlight,
    AwaitDurable,
    /// 服务端暂时性拒绝：已排定退避后重发，调用方不再持有这一条。
    RetryScheduled,
}

impl ReliableSendQueue {
    /// 构建队列并启动后台任务；收到 ack 需由调用方往 `on_ack` 注入。
    /// reader 与 writer 通常为同一实现体（如 SqlitePendingSendRepo）的两个 Arc。
    pub fn new(config: ReliableSendQueueConfig) -> Self {
        Self::spawn(config, None)
    }

    /// 同 [`Self::new`]，另装一个验活出口：帧发出后迟迟等不到 SendAck 时请求对当前连接验活
    /// （见 [`probe_link_if_send_stalled`]）。引擎建队列时用它；不装则不做这项检查。
    pub fn with_link_probe(
        config: ReliableSendQueueConfig,
        link_probe: Arc<dyn LinkProbe>,
    ) -> Self {
        Self::spawn(config, Some(link_probe))
    }

    fn spawn(config: ReliableSendQueueConfig, link_probe: Option<Arc<dyn LinkProbe>>) -> Self {
        let ReliableSendQueueConfig {
            outgoing,
            pending_reader,
            pending_writer,
            sender,
            message_store,
            current_user_id,
            bus,
            timeout_secs,
            max_retries,
            max_in_flight,
            metrics,
            start_paused,
        } = config;
        static QUEUE_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let queue_id = QUEUE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        debug!(queue_id, "reliable queue instance created");
        let (tx, mut rx) = mpsc::channel::<QueueCommand>(256);
        let max_in_flight = max_in_flight
            .unwrap_or(RELIABLE_QUEUE_MAX_IN_FLIGHT)
            .clamp(1, 1024);
        // 平时最多排满一个窗口；换连接时旧代号的帧还没被写出任务丢掉，所以留两个窗口。
        let (writer_tx, writer_rx) = mpsc::channel::<SendJob>(max_in_flight * 2);
        let (dispatch_generation, generation_rx) = watch::channel(0_u64);
        let writer = spawn_background_task(run_writer(
            sender.clone(),
            tx.clone(),
            writer_rx,
            generation_rx,
        ));
        let timeout_duration =
            Duration::from_secs(timeout_secs.unwrap_or(RELIABLE_QUEUE_TIMEOUT_SECS));
        let max_retries = max_retries.unwrap_or(RELIABLE_QUEUE_MAX_RETRIES);
        let adaptive_window = AdaptiveInFlightWindow::new(max_in_flight);

        let mut state = QueueState {
            outgoing,
            pending_reader,
            pending_writer,
            command_tx: tx.clone(),
            sender,
            message_store,
            current_user_id,
            bus,
            timeout_duration,
            max_retries,
            max_in_flight,
            adaptive_window,
            in_flight: HashMap::new(),
            awaiting_durable: HashMap::new(),
            retry_count: HashMap::new(),
            retry_backoff: HashMap::new(),
            pending_commits: HashMap::new(),
            metrics,
            link_probe,
            stall_probe_gate: SendStallProbeGate::default(),
            paused_since_ms: start_paused.then(now_millis),
            last_enqueued_at_ms: 0,
            writer_tx,
            writer_full_warned_at_ms: 0,
            dispatch_generation,
        };
        state
            .metrics
            .gauge("reliable_queue.max_in_flight", max_in_flight as i64);
        state.metrics.gauge(
            "reliable_queue.adaptive_in_flight",
            state.adaptive_window.current() as i64,
        );

        let worker = spawn_background_task(async move {
            // 先于任何命令：入队时钟从已持久化的待发续上（重启后新消息仍排在旧消息之后）。
            seed_enqueue_clock(&mut state).await;
            let mut tick = Box::pin(delay(Duration::from_secs(1)));
            loop {
                let stall_wait = send_stall_probe_wait(&state);
                tokio::select! {
                    Some(cmd) = rx.recv() => {
                        debug!(queue_id, "reliable queue received command");
                        if let Err(e) = handle_command(&mut state, cmd).await {
                            warn!(%e, "reliable queue command error");
                        }
                    }
                    _ = &mut tick => {
                        tick = Box::pin(delay(Duration::from_secs(1)));
                        if let Err(e) = check_timeout(&mut state).await {
                            warn!(%e, "reliable queue timeout check error");
                        }
                        probe_link_if_send_stalled(&mut state);
                    }
                    _ = delay(stall_wait.unwrap_or_default()), if stall_wait.is_some() => {
                        probe_link_if_send_stalled(&mut state);
                    }
                    else => break,
                }
            }
        });

        Self { tx, worker, writer }
    }

    /// 入队发送（持久化后由 worker 按序发送，SDK 内部仅 IMMessage）
    pub async fn enqueue(&self, message: IMMessage) -> Result<()> {
        let (resp, rx) = oneshot::channel();
        self.tx
            .send(QueueCommand::Enqueue {
                message: Box::new(message),
                resp,
            })
            .await
            .map_err(|_| {
                CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed")
            })?;
        rx.await.map_err(|_| {
            CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed")
        })?
    }

    /// 将收到的 SendAck 注入队列（由 Dispatcher 或 Engine 在收到下行 ack 时调用）
    pub async fn on_ack(&self, ack: SendAck) -> Result<()> {
        self.tx
            .send(QueueCommand::AckReceived(Box::new(ack)))
            .await
            .map_err(|_| CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed"))
    }

    /// 登录专用：原子清空 in_flight + pending，避免会话切换时脏队列阻塞新消息。
    pub async fn reset_pending_on_login(&self) -> Result<Vec<String>> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(QueueCommand::ResetPendingOnLogin { resp: tx })
            .await
            .map_err(|_| {
                CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed")
            })?;
        rx.await.map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::InternalError,
                "reliable queue reset response dropped",
            )
        })?
    }

    /// 链路不可用：暂停派发，冻结超时计时（长时间断网不会把在途消息耗成失败）。
    pub async fn pause(&self) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(QueueCommand::Pause { resp: tx })
            .await
            .map_err(|_| {
                CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed")
            })?;
        rx.await
            .map_err(|_| CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed"))
    }

    /// 链路恢复：解除暂停并立即派发；新连接（`resend_in_flight`）上在途条目以原 `client_msg_id`
    /// 立即重发。顺带自愈孤儿 sending / 跨账号脏 pending。返回被收敛为失败的 `client_msg_id`。
    pub async fn resume(&self, resend_in_flight: bool) -> Result<Vec<String>> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(QueueCommand::Resume {
                resend_in_flight,
                resp: tx,
            })
            .await
            .map_err(|_| {
                CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed")
            })?;
        rx.await.map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::InternalError,
                "reliable queue resume response dropped",
            )
        })?
    }

    /// 同一用户重新 prepare：创建时间早于 `max_age_ms` 的待发标为失败并通知界面，其余保留。
    pub async fn expire_stale_pending(&self, max_age_ms: u64) -> Result<Vec<String>> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(QueueCommand::ExpireStalePending {
                max_age_ms,
                resp: tx,
            })
            .await
            .map_err(|_| {
                CoreSdkError::localized(ErrorCode::InternalError, "reliable queue closed")
            })?;
        rx.await.map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::InternalError,
                "reliable queue expire response dropped",
            )
        })?
    }

    /// 当前在途的条数（帧已派发、还在等 SendAck）；队列已停时为 0。链路托管前据此给在途的发送
    /// 一点时间收尾，免得消息停在「发送中」直到应用回到前台。
    pub(crate) async fn in_flight(&self) -> usize {
        let (resp, rx) = oneshot::channel();
        let asked = self.tx.send(QueueCommand::InFlight { resp }).await;
        if asked.is_err() {
            return 0;
        }
        rx.await.unwrap_or(0)
    }

    pub(crate) fn shutdown(&self) {
        self.worker.abort();
        self.writer.abort();
    }
}

#[async_trait::async_trait]
impl ReliableSendQueuePort for ReliableSendQueue {
    fn projects_outgoing_conversation(&self) -> bool {
        true
    }
    async fn enqueue(&self, message: IMMessage) -> Result<()> {
        ReliableSendQueue::enqueue(self, message).await
    }

    async fn on_ack(&self, ack: SendAck) -> Result<()> {
        ReliableSendQueue::on_ack(self, ack).await
    }

    async fn reset_pending_on_login(&self) -> Result<Vec<String>> {
        ReliableSendQueue::reset_pending_on_login(self).await
    }
}

impl Drop for ReliableSendQueue {
    fn drop(&mut self) {
        // Drop JoinHandle 会 detach 任务；显式 abort 才能在会话结束时停止旧队列重试。
        self.shutdown();
    }
}

async fn handle_command(st: &mut QueueState, cmd: QueueCommand) -> Result<()> {
    match cmd {
        QueueCommand::Enqueue { message: msg, resp } => {
            st.metrics.counter("reliable_queue.enqueue_total", 1);
            let msg = *msg;
            let enqueued_at_ms = next_enqueue_ms(st, now_millis());
            let mut optimistic = msg.clone();
            optimistic.server_id = msg.client_msg_id.clone();
            let sort_ts = match msg.local_state.sort_ts {
                0 => enqueued_at_ms,
                sort_ts => sort_ts,
            };
            optimistic.local_state = MessageLocalState {
                sending: true,
                failed: false,
                is_local: true,
                uploading: false,
                upload_progress: msg.local_state.upload_progress,
                sort_ts,
            };
            let entry = PendingSendVo {
                client_msg_id: msg.client_msg_id.clone(),
                conversation_id: msg.conversation_id.clone(),
                message: msg,
                enqueued_at_ms,
            };
            let result = st.outgoing.enqueue_send(&optimistic, &entry).await;
            if let Err(error) = result {
                let _ = resp.send(Err(error));
                return Ok(());
            }
            st.bus
                .publish(SdkEvent::Message(MessageEvent::ReceivedBatch {
                    messages: vec![optimistic],
                }));
            let _ = resp.send(Ok(()));
            try_send_next(st).await?;
        }
        QueueCommand::AckReceived(ack) => {
            st.metrics.counter("reliable_queue.ack_received_total", 1);
            let ack = *ack;
            let active_conversation = st
                .in_flight
                .get(&ack.client_msg_id)
                .map(|v| &v.entry.conversation_id)
                .or_else(|| {
                    st.awaiting_durable
                        .get(&ack.client_msg_id)
                        .map(|v| &v.entry.conversation_id)
                })
                .or_else(|| {
                    st.pending_commits
                        .get(&ack.client_msg_id)
                        .map(|(m, _)| &m.conversation_id)
                });
            if active_conversation.is_some_and(|cid| !ack_matches_conversation(&ack, cid)) {
                return Ok(());
            }
            if let Some((message, _)) = st.pending_commits.get(&ack.client_msg_id)
                && (!message.local_state.failed
                    || crate::infrastructure::protocol::send_ack::durable_accepted_from_ack(&ack)
                        .is_none())
            {
                return Ok(());
            }
            if let Some(in_flight) = st.in_flight.remove(&ack.client_msg_id) {
                match apply_ack_and_publish(st, &in_flight.entry, ack).await {
                    AckApplyResult::Terminal | AckApplyResult::RetryScheduled => {}
                    AckApplyResult::KeepInFlight => {
                        // 服务端回了话（虽未终态）：连接是活的，「没回执」从现在重新计时。
                        st.in_flight.insert(
                            in_flight.entry.client_msg_id.clone(),
                            InFlightSend {
                                sent_at_ms: now_millis(),
                                ..in_flight
                            },
                        );
                    }
                    AckApplyResult::AwaitDurable => {
                        st.awaiting_durable.insert(
                            in_flight.entry.client_msg_id.clone(),
                            AwaitingDurableAck {
                                entry: in_flight.entry,
                                deadline_ms: deadline_after(st.timeout_duration),
                            },
                        );
                    }
                }
            } else if let Some(awaiting) = st.awaiting_durable.remove(&ack.client_msg_id) {
                match apply_ack_and_publish(st, &awaiting.entry, ack).await {
                    AckApplyResult::Terminal | AckApplyResult::RetryScheduled => {}
                    AckApplyResult::KeepInFlight | AckApplyResult::AwaitDurable => {
                        st.awaiting_durable.insert(
                            awaiting.entry.client_msg_id.clone(),
                            AwaitingDurableAck {
                                entry: awaiting.entry,
                                deadline_ms: awaiting.deadline_ms,
                            },
                        );
                    }
                }
            } else if let Some(entry) = st.pending_reader.get(&ack.client_msg_id).await? {
                if !ack_matches_conversation(&ack, &entry.conversation_id) {
                    return Ok(());
                }
                // Still queued but not in flight: waiting out a retry backoff, or for a free send
                // slot. Settling it takes no slot, so it happens now rather than when the entry
                // would next be picked to send; until then the message would show as sending
                // although the server already answered for it.
                st.retry_backoff.remove(&entry.client_msg_id);
                match apply_ack_and_publish(st, &entry, ack).await {
                    AckApplyResult::Terminal | AckApplyResult::RetryScheduled => {}
                    AckApplyResult::KeepInFlight => {
                        st.in_flight.insert(
                            entry.client_msg_id.clone(),
                            InFlightSend {
                                entry,
                                deadline_ms: deadline_after(st.timeout_duration),
                                sent_at_ms: now_millis(),
                                send_failed: false,
                            },
                        );
                    }
                    AckApplyResult::AwaitDurable => {
                        st.awaiting_durable.insert(
                            entry.client_msg_id.clone(),
                            AwaitingDurableAck {
                                entry,
                                deadline_ms: deadline_after(st.timeout_duration),
                            },
                        );
                    }
                }
            } else if crate::infrastructure::protocol::send_ack::accepted_from_ack(&ack).is_some()
                || crate::infrastructure::protocol::send_ack::error_message_from_ack(&ack).is_some()
            {
                match apply_orphan_durable_ack(st, &ack).await {
                    Ok(false) => return Ok(()),
                    Ok(true) => {}
                    Err(error) => {
                        warn!(%error, client_msg_id = %ack.client_msg_id, "apply orphan durable ack failed");
                        return Ok(());
                    }
                }
                st.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
                    ack: Box::new(ack),
                }));
            }
            try_send_next(st).await?;
        }
        QueueCommand::SendAttemptFinished {
            entry,
            retries,
            result,
        } => {
            handle_send_attempt_finished(st, *entry, retries, result).await?;
        }
        QueueCommand::ResetPendingOnLogin { resp } => {
            let result = reset_pending_on_login(st).await;
            let _ = resp.send(result);
        }
        QueueCommand::Pause { resp } => {
            pause(st);
            let _ = resp.send(());
        }
        QueueCommand::Resume {
            resend_in_flight,
            resp,
        } => {
            let result = resume(st, resend_in_flight).await;
            let _ = resp.send(result);
        }
        QueueCommand::ExpireStalePending { max_age_ms, resp } => {
            let result = expire_stale_pending(st, max_age_ms).await;
            let _ = resp.send(result);
        }
        QueueCommand::RetryBackoffElapsed {
            client_msg_id,
            retries,
        } => {
            // 只认最近一次排定的到期；期间被登录重置、跨账号清理过的条目已不在表里。
            if st.retry_backoff.get(&client_msg_id) == Some(&retries) {
                st.retry_backoff.remove(&client_msg_id);
                debug!(%client_msg_id, retries, "reliable queue retry backoff elapsed");
            }
            try_send_next(st).await?;
        }
        QueueCommand::InFlight { resp } => {
            let _ = resp.send(st.in_flight.len());
        }
        #[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
        QueueCommand::Handled(done) => {
            let _ = done.send(());
        }
    }
    record_queue_health(st);
    Ok(())
}

mod window;
use window::{
    note_send_congestion, note_send_success, probe_link_if_send_stalled, record_queue_health,
    send_stall_probe_wait,
};
mod retry;
use retry::{
    bump_dispatch_generation, dispatch_send_attempt, do_send_one, handle_send_attempt_finished,
    mark_send_failed_and_publish, note_writer_full, run_writer, schedule_retry_after_backoff,
    try_send_next,
};
mod recovery;
use recovery::{
    check_timeout, expire_stale_pending, next_enqueue_ms, note_persisted_enqueue_times, pause,
    recover_pending_for_current_user, reset_pending_on_login, resume, seed_enqueue_clock,
};
mod confirmation;
use confirmation::{
    ack_matches_conversation, apply_ack_and_publish, apply_orphan_durable_ack,
    check_awaiting_durable_timeout, log_send_latency, orphan_durable_ack_should_update,
    persist_terminal, reconcile_awaiting_durable_terminal_states,
    reconcile_in_flight_terminal_states, retry_pending_commits,
};

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/reliable_queue/actor/adaptive_window_tests.rs"]
mod adaptive_window_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/reliable_queue/actor/unsent_resend_tests.rs"]
mod unsent_resend_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/reliable_queue/actor/stall_probe_tests.rs"]
mod stall_probe_tests;
