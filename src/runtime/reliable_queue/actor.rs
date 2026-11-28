//! 可靠队列 Actor — 单任务循环：enqueue / ack / timeout → 转移

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use flare_proto::common::SendAck;
use rand::Rng;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{debug, warn};

use crate::domain::message::model::{MessageLocalState, MessageStatus};
use crate::domain::util::id;
use crate::domain::util::{
    RELIABLE_QUEUE_MAX_IN_FLIGHT, RELIABLE_QUEUE_MAX_RETRIES, RELIABLE_QUEUE_TIMEOUT_SECS,
};
use crate::domain::util::{deadline_after, is_deadline_elapsed};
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
use crate::runtime::executor::spawn_background_task;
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
            paused_since_ms: start_paused.then(id::now_millis),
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
            let enqueued_at_ms = next_enqueue_ms(st, id::now_millis());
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
                                sent_at_ms: id::now_millis(),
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
                                sent_at_ms: id::now_millis(),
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

fn record_queue_health(st: &QueueState) {
    st.metrics
        .gauge("reliable_queue.in_flight", st.in_flight.len() as i64);
    st.metrics.gauge(
        "reliable_queue.awaiting_durable",
        st.awaiting_durable.len() as i64,
    );
    st.metrics.gauge(
        "reliable_queue.retry_backoff",
        st.retry_backoff.len() as i64,
    );
    st.metrics.gauge(
        "reliable_queue.adaptive_in_flight",
        st.adaptive_window.current() as i64,
    );
}

fn note_send_success(st: &mut QueueState) {
    if st.adaptive_window.note_success() {
        let current = st.adaptive_window.current();
        debug!(
            current,
            max = st.max_in_flight,
            "reliable queue adaptive in-flight window increased"
        );
        st.metrics
            .gauge("reliable_queue.adaptive_in_flight", current as i64);
    }
}

fn note_send_congestion(st: &mut QueueState, reason: &'static str) {
    if st.adaptive_window.note_congestion() {
        let current = st.adaptive_window.current();
        debug!(
            current,
            max = st.max_in_flight,
            reason,
            "reliable queue adaptive in-flight window reduced"
        );
        st.metrics
            .gauge("reliable_queue.adaptive_in_flight", current as i64);
    }
}

async fn mark_send_failed_and_publish(
    st: &mut QueueState,
    entry: &PendingSendVo,
    reason: &str,
) -> Result<()> {
    let message = MessageDeliveryService::mark_failed(&entry.message);
    let event = SdkEvent::Message(MessageEvent::SendFailed {
        client_msg_id: entry.client_msg_id.clone(),
        reason: reason.to_string(),
        error: crate::domain::SendFailure::local_reason(reason),
    });
    persist_terminal(st, message, vec![event]).await
}

fn dispatch_send_attempt(st: &mut QueueState, entry: PendingSendVo, retries: u32) {
    st.metrics.counter_with_labels(
        "reliable_queue.send_attempt_total",
        &[MetricLabel::new("retry", retries.to_string())],
        1,
    );
    let client_msg_id = entry.client_msg_id.clone();
    st.in_flight.insert(
        client_msg_id,
        InFlightSend {
            entry: entry.clone(),
            deadline_ms: deadline_after(st.timeout_duration),
            sent_at_ms: id::now_millis(),
            send_failed: false,
        },
    );

    debug!(client_msg_id = %entry.client_msg_id, retries, "reliable queue dispatching send attempt");
    // 派发顺序就是写出顺序：`try_send_next` 按入队先后派发，写出任务按收到的先后写。
    let generation = *st.dispatch_generation.borrow();
    let job = SendJob {
        entry,
        retries,
        generation,
    };
    // 只有重试走得到这里：首次派发在 `try_send_next` 里先看了空位，这个队列又只有 actor 写。
    // 重试的条目已经派发过，排序不受影响；它留在 in_flight，到期再走超时路径重发或判失败。
    if matches!(
        st.writer_tx.try_send(job),
        Err(mpsc::error::TrySendError::Full(_))
    ) {
        note_writer_full(st);
    }
}

/// 写出队列满：计数，并限频告警。
fn note_writer_full(st: &mut QueueState) {
    st.metrics.counter("reliable_queue.writer_full_total", 1);
    let now = id::now_millis();
    if now.saturating_sub(st.writer_full_warned_at_ms) >= WRITER_FULL_WARN_INTERVAL_MS {
        st.writer_full_warned_at_ms = now;
        warn!(
            in_flight = st.in_flight.len(),
            "reliable queue writer is full, holding sends"
        );
    }
}

/// 新连接上整体重发、登录清空：之前派发、还没写出的帧作废，正在写的那条也放弃。
fn bump_dispatch_generation(st: &QueueState) {
    st.dispatch_generation
        .send_modify(|generation| *generation = generation.wrapping_add(1));
}

/// 唯一的写出任务：严格按派发顺序把帧写到连接上，写完一条（交给传输层）再写下一条；回执照旧异步回来，
/// 不在这里等。写出结果回流给 actor，由它统一处理重试与失败。
async fn run_writer(
    sender: Arc<PacketSender>,
    command_tx: mpsc::Sender<QueueCommand>,
    mut jobs: mpsc::Receiver<SendJob>,
    mut generation: watch::Receiver<u64>,
) {
    while let Some(job) = jobs.recv().await {
        if job.generation != *generation.borrow_and_update() {
            // 旧连接上派发的：新连接上已按入队顺序重新派发。
            continue;
        }
        let result = tokio::select! {
            result = do_send_one(&sender, &job.entry) => result,
            changed = generation.changed() => {
                if changed.is_err() {
                    return;
                }
                // 写到一半连接换了：这次作废，新连接上的重发已经排在后面。
                continue;
            }
        };
        debug!(
            client_msg_id = %job.entry.client_msg_id,
            ok = result.is_ok(),
            "reliable queue send attempt finished"
        );
        if command_tx
            .send(QueueCommand::SendAttemptFinished {
                entry: Box::new(job.entry),
                retries: job.retries,
                result,
            })
            .await
            .is_err()
        {
            return;
        }
    }
}

async fn handle_send_attempt_finished(
    st: &mut QueueState,
    entry: PendingSendVo,
    retries: u32,
    result: Result<()>,
) -> Result<()> {
    if result.is_ok() {
        return Ok(());
    }
    let current_retries = st
        .retry_count
        .get(&entry.client_msg_id)
        .copied()
        .unwrap_or(0);
    if current_retries != retries {
        return Ok(());
    }
    let Some(in_flight) = st.in_flight.remove(&entry.client_msg_id) else {
        return Ok(());
    };
    let entry = in_flight.entry;
    let Err(error) = result else {
        return Ok(());
    };
    if st.paused_since_ms.is_some() {
        // 链路正不可用：这次没发出去不怪这条消息，不计重试；恢复时随在途条目一起重发。
        debug!(%error, client_msg_id = %entry.client_msg_id, "send attempt failed while the link is paused; resending on resume");
        st.in_flight.insert(
            entry.client_msg_id.clone(),
            InFlightSend {
                entry,
                deadline_ms: deadline_after(st.timeout_duration),
                sent_at_ms: id::now_millis(),
                send_failed: true,
            },
        );
        return Ok(());
    }
    note_send_congestion(st, "send_error");
    match MessageDeliveryService::decide_send_attempt_failure(retries, st.max_retries) {
        RetryDecision::Retry { next_retry_count } => {
            st.metrics.counter("reliable_queue.send_retry_total", 1);
            st.retry_count
                .insert(entry.client_msg_id.clone(), next_retry_count);
            warn!(
                %error,
                client_msg_id = %entry.client_msg_id,
                retries = next_retry_count,
                "send attempt failed, keep entry in pending queue for retry"
            );
            st.in_flight.insert(
                entry.client_msg_id.clone(),
                InFlightSend {
                    entry,
                    deadline_ms: deadline_after(st.timeout_duration),
                    sent_at_ms: id::now_millis(),
                    send_failed: true,
                },
            );
        }
        RetryDecision::Fail { reason } => {
            st.metrics.counter("reliable_queue.send_failed_total", 1);
            mark_send_failed_and_publish(st, &entry, reason).await?;
            try_send_next(st).await?;
        }
    }
    Ok(())
}

async fn reset_pending_on_login(st: &mut QueueState) -> Result<Vec<String>> {
    let mut dropped = Vec::new();
    // 清空的条目不能再被写出。
    bump_dispatch_generation(st);
    // 退避中的条目仍在 pending 里，下面按 pending 一并判失败；这里只撤掉它们的重发排期。
    retry_pending_commits(st).await;
    if !st.pending_commits.is_empty() {
        return Err(crate::error::CoreSdkError::system(
            "outgoing terminal commit is pending",
        ));
    }
    st.retry_backoff.clear();

    let in_flight_entries = st
        .in_flight
        .drain()
        .map(|(_, in_flight)| in_flight.entry)
        .collect::<Vec<_>>();
    for in_flight in in_flight_entries {
        let id = in_flight.client_msg_id.clone();
        mark_send_failed_and_publish(
            st,
            &in_flight,
            "pending queue dropped during login session reset",
        )
        .await?;
        dropped.push(id);
    }
    let awaiting_entries = st
        .awaiting_durable
        .drain()
        .map(|(_, awaiting)| awaiting.entry)
        .collect::<Vec<_>>();
    for awaiting in awaiting_entries {
        let id = awaiting.client_msg_id.clone();
        mark_send_failed_and_publish(
            st,
            &awaiting,
            "server accepted queue dropped during login session reset",
        )
        .await?;
        dropped.push(id);
    }

    let pending_entries = st.pending_reader.list().await?;
    for entry in pending_entries {
        mark_send_failed_and_publish(
            st,
            &entry,
            "pending queue dropped during login session reset",
        )
        .await?;
        dropped.push(entry.client_msg_id);
    }

    dropped.sort();
    dropped.dedup();
    Ok(dropped)
}

fn pause(st: &mut QueueState) {
    if st.paused_since_ms.is_none() {
        st.paused_since_ms = Some(id::now_millis());
        debug!(
            in_flight = st.in_flight.len(),
            awaiting_durable = st.awaiting_durable.len(),
            "reliable queue paused: the link is down"
        );
    }
}

async fn resume(st: &mut QueueState, resend_in_flight: bool) -> Result<Vec<String>> {
    let now = id::now_millis();
    let paused_for = st
        .paused_since_ms
        .take()
        .map(|since| now.saturating_sub(since))
        .unwrap_or(0);
    // 暂停期间计时冻结：恢复后按暂停时长顺延，断网多久都不会把消息耗成超时失败。
    for awaiting in st.awaiting_durable.values_mut() {
        awaiting.deadline_ms = awaiting.deadline_ms.saturating_add(paused_for);
    }
    if resend_in_flight {
        // 新连接：在途条目在旧连接上的回执不会再来，立即以原 client_msg_id 重发（重试次数不变）。
        // 旧代号作废：还没写出的旧帧不会插到按入队顺序重发的前面。
        bump_dispatch_generation(st);
        let resend = st.in_flight.len();
        st.in_flight.clear();
        if resend > 0 {
            debug!(
                resend,
                "reliable queue: resending in-flight entries on the new connection"
            );
        }
    } else {
        for in_flight in st.in_flight.values_mut() {
            in_flight.deadline_ms = in_flight.deadline_ms.saturating_add(paused_for);
        }
    }
    recover_pending_for_current_user(st).await
}

/// 同一用户重新 prepare 时，太旧的待发标为失败（[`QueueCommand::ExpireStalePending`]）。
async fn expire_stale_pending(st: &mut QueueState, max_age_ms: u64) -> Result<Vec<String>> {
    let cutoff = id::now_millis().saturating_sub(max_age_ms);
    let mut expired = Vec::new();
    for entry in st.pending_reader.list().await? {
        if entry.enqueued_at_ms >= cutoff || st.pending_commits.contains_key(&entry.client_msg_id) {
            continue;
        }
        st.in_flight.remove(&entry.client_msg_id);
        st.awaiting_durable.remove(&entry.client_msg_id);
        st.retry_backoff.remove(&entry.client_msg_id);
        mark_send_failed_and_publish(st, &entry, PENDING_EXPIRED_BEFORE_RESUME).await?;
        expired.push(entry.client_msg_id);
    }
    Ok(expired)
}

/// 同一用户重新 prepare 时被判失败的待发的原因（创建时间超过恢复窗口）。
pub(crate) const PENDING_EXPIRED_BEFORE_RESUME: &str = "pending send expired before reconnect";

async fn recover_pending_for_current_user(st: &mut QueueState) -> Result<Vec<String>> {
    // 连接（重新）建好后调用：旧连接上没回执的尝试不再作数，新连接可以立即被验活。
    st.stall_probe_gate.on_new_connection(id::now_millis());
    let current_user_id = st.current_user_id.read().await.clone();
    if current_user_id.trim().is_empty() {
        return Ok(Vec::new());
    }

    let pending_entries = st.pending_reader.list().await?;
    note_persisted_enqueue_times(st, &pending_entries);
    let pending_ids: Vec<String> = pending_entries
        .iter()
        .map(|entry| entry.client_msg_id.clone())
        .collect();

    let mut affected = Vec::new();

    let cross_account_ids = st
        .message_store
        .heal_cross_account_pending_messages(&current_user_id, &pending_ids)
        .await?;
    for client_msg_id in &cross_account_ids {
        let _ = st.pending_writer.pop(client_msg_id).await?;
        st.retry_count.remove(client_msg_id);
        st.retry_backoff.remove(client_msg_id);
        st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id: client_msg_id.clone(),
            reason: crate::domain::REASON_PENDING_ANOTHER_ACCOUNT.to_string(),
            error: crate::domain::SendFailure::local_reason(
                crate::domain::REASON_PENDING_ANOTHER_ACCOUNT,
            ),
        }));
    }
    affected.extend(cross_account_ids);

    let remaining_entries = st.pending_reader.list().await?;
    let remaining_ids: Vec<String> = remaining_entries
        .iter()
        .map(|entry| entry.client_msg_id.clone())
        .collect();
    let orphan_ids = st
        .message_store
        .heal_orphan_sending_messages(&current_user_id, &remaining_ids)
        .await?;
    for client_msg_id in &orphan_ids {
        st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id: client_msg_id.clone(),
            reason: REASON_ORPHAN_RECOVERED.to_string(),
            error: crate::domain::SendFailure::local_reason(REASON_ORPHAN_RECOVERED),
        }));
    }
    affected.extend(orphan_ids);

    // 上一次尝试没能发出去的消息：连接刚恢复，立即重发（重试次数照旧累计），不等到超时。
    // 只按超时重发时，断线期间发出的消息要在重连之后再等一个完整的超时（`ack_timeout_secs`，SdkConfig
    // 默认 10 s；队列没拿到配置时兜底 120 s）。
    let unsent = st
        .in_flight
        .iter()
        .filter(|(_, in_flight)| in_flight.send_failed)
        .map(|(client_msg_id, _)| client_msg_id.clone())
        .collect::<Vec<_>>();
    if !unsent.is_empty() {
        debug!(
            count = unsent.len(),
            "reliable queue: resending entries whose last attempt never left the client"
        );
        for client_msg_id in &unsent {
            st.in_flight.remove(client_msg_id);
        }
    }

    affected.sort();
    affected.dedup();
    try_send_next(st).await?;
    Ok(affected)
}

async fn check_timeout(st: &mut QueueState) -> Result<()> {
    retry_pending_commits(st).await;
    if st.paused_since_ms.is_some() {
        // 暂停期间不判超时、不派发；只收敛本地已有终态的条目（例如经同步已落库的消息）。
        reconcile_in_flight_terminal_states(st).await?;
        reconcile_awaiting_durable_terminal_states(st).await?;
        return Ok(());
    }
    if reconcile_in_flight_terminal_states(st).await? {
        try_send_next(st).await?;
        return Ok(());
    }
    if reconcile_awaiting_durable_terminal_states(st).await? {
        try_send_next(st).await?;
        return Ok(());
    }
    check_awaiting_durable_timeout(st).await?;
    let ids = st.in_flight.keys().cloned().collect::<Vec<_>>();
    for client_msg_id in ids {
        let Some(in_flight) = st.in_flight.remove(&client_msg_id) else {
            continue;
        };
        let entry = in_flight.entry;
        if is_deadline_elapsed(in_flight.deadline_ms) {
            note_send_congestion(st, "ack_timeout");
            let retries = st
                .retry_count
                .get(&entry.client_msg_id)
                .copied()
                .unwrap_or(0);
            match MessageDeliveryService::decide_timeout_expiry(retries, st.max_retries) {
                RetryDecision::Fail { reason } => {
                    st.metrics.counter_with_labels(
                        "reliable_queue.send_failed_total",
                        &[MetricLabel::new("reason", "timeout")],
                        1,
                    );
                    mark_send_failed_and_publish(st, &entry, reason).await?;
                }
                RetryDecision::Retry { next_retry_count } => {
                    st.metrics.counter_with_labels(
                        "reliable_queue.send_retry_total",
                        &[MetricLabel::new("reason", "timeout")],
                        1,
                    );
                    st.retry_count
                        .insert(entry.client_msg_id.clone(), next_retry_count);
                    dispatch_send_attempt(st, entry, next_retry_count);
                }
            }
        } else {
            st.in_flight.insert(
                entry.client_msg_id.clone(),
                InFlightSend {
                    entry,
                    deadline_ms: in_flight.deadline_ms,
                    sent_at_ms: in_flight.sent_at_ms,
                    send_failed: in_flight.send_failed,
                },
            );
        }
    }
    try_send_next(st).await?;
    Ok(())
}

/// 入队时刻：严格递增（见 [`QueueState::last_enqueued_at_ms`]）。
fn next_enqueue_ms(st: &mut QueueState, now_ms: u64) -> u64 {
    let at = now_ms.max(st.last_enqueued_at_ms.saturating_add(1));
    st.last_enqueued_at_ms = at;
    at
}

/// 已持久化的待发里最晚的入队时刻也算进入队时钟。
fn note_persisted_enqueue_times(st: &mut QueueState, entries: &[PendingSendVo]) {
    if let Some(latest) = entries.iter().map(|entry| entry.enqueued_at_ms).max() {
        st.last_enqueued_at_ms = st.last_enqueued_at_ms.max(latest);
    }
}

async fn seed_enqueue_clock(st: &mut QueueState) {
    match st.pending_reader.list().await {
        Ok(entries) => note_persisted_enqueue_times(st, &entries),
        Err(error) => {
            warn!(%error, "reading the persisted pending queue to seed the enqueue clock failed")
        }
    }
}

/// 离下一次可能要验活还有多久（见 [`SendStallProbeGate::next_due_ms`]）；暂停、没装验活出口、
/// 没有未回执的尝试时为 `None`。
fn send_stall_probe_wait(st: &QueueState) -> Option<Duration> {
    if st.paused_since_ms.is_some() || st.link_probe.is_none() {
        return None;
    }
    let due = st.stall_probe_gate.next_due_ms(
        st.in_flight
            .values()
            .filter(|in_flight| !in_flight.send_failed)
            .map(|in_flight| in_flight.sent_at_ms),
    )?;
    Some(Duration::from_millis(due.saturating_sub(id::now_millis())))
}

/// 有尝试发出 [`SEND_STALL_PROBE_AFTER`] 仍没等到 SendAck：请求对当前连接验活一次
/// （去抖见 [`SendStallProbeGate`]）。
///
/// 半开连接上帧照样「发送成功」（写进了本机缓冲），回执却永远不来；不验活就只能等 ACK 超时
/// 在同一条死连接上重发，直到重试耗尽判失败。验活在验活窗口（`probeWakeTimeoutMs`）内把死连接断开，
/// 重连后照常重发。
///
/// 只看帧确实交给了传输层的尝试（`send_failed == false`）：没连上时发送直接失败，不算进来。
/// 这里只请求验活，不改任何超时、重试与窗口状态。
fn probe_link_if_send_stalled(st: &mut QueueState) {
    if st.paused_since_ms.is_some() {
        return;
    }
    let Some(probe) = st.link_probe.as_ref() else {
        return;
    };
    let now = id::now_millis();
    let unanswered = st
        .in_flight
        .values()
        .filter(|in_flight| !in_flight.send_failed)
        .map(|in_flight| in_flight.sent_at_ms);
    if !st.stall_probe_gate.should_probe(now, unanswered) {
        return;
    }
    st.stall_probe_gate.record_probe(now);
    st.metrics.counter("reliable_queue.stall_probe_total", 1);
    debug!(
        in_flight = st.in_flight.len(),
        "reliable queue: send unanswered for {:?}; probing the connection", SEND_STALL_PROBE_AFTER
    );
    probe.request_probe();
}

async fn check_awaiting_durable_timeout(st: &mut QueueState) -> Result<()> {
    let ids = st.awaiting_durable.keys().cloned().collect::<Vec<_>>();
    for client_msg_id in ids {
        let Some(awaiting) = st.awaiting_durable.remove(&client_msg_id) else {
            continue;
        };
        let entry = awaiting.entry;
        if !is_deadline_elapsed(awaiting.deadline_ms) {
            st.awaiting_durable.insert(
                entry.client_msg_id.clone(),
                AwaitingDurableAck {
                    entry,
                    deadline_ms: awaiting.deadline_ms,
                },
            );
            continue;
        }

        note_send_congestion(st, "durable_ack_timeout");
        let retries = st
            .retry_count
            .get(&entry.client_msg_id)
            .copied()
            .unwrap_or(0);
        match MessageDeliveryService::decide_timeout_expiry(retries, st.max_retries) {
            RetryDecision::Retry { next_retry_count } => {
                st.metrics.counter_with_labels(
                    "reliable_queue.send_retry_total",
                    &[MetricLabel::new("reason", "durable_ack_timeout")],
                    1,
                );
                st.retry_count
                    .insert(entry.client_msg_id.clone(), next_retry_count);
                dispatch_send_attempt(st, entry, next_retry_count);
            }
            RetryDecision::Fail { reason } => {
                st.metrics.counter_with_labels(
                    "reliable_queue.send_failed_total",
                    &[MetricLabel::new("reason", "durable_ack_timeout")],
                    1,
                );
                mark_send_failed_and_publish(st, &entry, reason).await?;
            }
        }
    }
    Ok(())
}

/// SDK 内补偿：对账 in-flight 与本地消息终态。
///
/// 典型场景：
/// - SendAck 丢失，但下行消息已落库（status>=Sent 且 server_id/seq 已回填）；
/// - 本地消息已被其他路径收敛为 Failed。
///
/// 命中终态时在 SDK 内原子收敛队列，避免前端长期“发送中”。
async fn reconcile_in_flight_terminal_states(st: &mut QueueState) -> Result<bool> {
    let ids = st.in_flight.keys().cloned().collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(false);
    }
    // 批量读取所有 in-flight 对应本地消息，避免每条一次 DB 往返（高在途时抢占 sqlx 连接池）。
    let snapshot_by_id: HashMap<String, DeliveryLocalSnapshot> = st
        .message_store
        .get_by_client_msg_ids(&ids)
        .await?
        .iter()
        .map(|message| {
            (
                message.client_msg_id.clone(),
                DeliveryLocalSnapshot::from(message),
            )
        })
        .collect();
    let mut progressed = false;

    for client_msg_id in ids {
        let Some(in_flight) = st.in_flight.remove(&client_msg_id) else {
            continue;
        };
        let entry = in_flight.entry;
        let local_snapshot = snapshot_by_id
            .get(&entry.client_msg_id)
            .filter(|snapshot| snapshot.conversation_id == entry.conversation_id);

        match MessageDeliveryService::reconcile_in_flight(local_snapshot, &entry.client_msg_id) {
            InFlightReconcileDecision::KeepWaiting => {
                st.in_flight.insert(
                    entry.client_msg_id.clone(),
                    InFlightSend {
                        entry,
                        deadline_ms: in_flight.deadline_ms,
                        sent_at_ms: in_flight.sent_at_ms,
                        send_failed: in_flight.send_failed,
                    },
                );
            }
            InFlightReconcileDecision::MarkFailed { reason } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
                    client_msg_id: entry.client_msg_id.clone(),
                    reason: reason.to_string(),
                    error: crate::domain::SendFailure::local_reason(reason),
                }));
                progressed = true;
            }
            InFlightReconcileDecision::SynthesizeAck { snapshot } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
                    ack: Box::new(crate::infrastructure::protocol::send_ack::synthetic_ack(
                        &entry.client_msg_id,
                        &snapshot,
                    )),
                }));
                progressed = true;
            }
        }
    }

    Ok(progressed)
}

async fn reconcile_awaiting_durable_terminal_states(st: &mut QueueState) -> Result<bool> {
    let ids = st.awaiting_durable.keys().cloned().collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(false);
    }
    let snapshot_by_id: HashMap<String, DeliveryLocalSnapshot> = st
        .message_store
        .get_by_client_msg_ids(&ids)
        .await?
        .iter()
        .map(|message| {
            (
                message.client_msg_id.clone(),
                DeliveryLocalSnapshot::from(message),
            )
        })
        .collect();
    let mut progressed = false;

    for client_msg_id in ids {
        let Some(awaiting) = st.awaiting_durable.remove(&client_msg_id) else {
            continue;
        };
        let entry = awaiting.entry;
        let local_snapshot = snapshot_by_id
            .get(&entry.client_msg_id)
            .filter(|snapshot| snapshot.conversation_id == entry.conversation_id);

        match MessageDeliveryService::reconcile_in_flight(local_snapshot, &entry.client_msg_id) {
            InFlightReconcileDecision::KeepWaiting => {
                st.awaiting_durable.insert(
                    entry.client_msg_id.clone(),
                    AwaitingDurableAck {
                        entry,
                        deadline_ms: awaiting.deadline_ms,
                    },
                );
            }
            InFlightReconcileDecision::MarkFailed { reason } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
                    client_msg_id: entry.client_msg_id.clone(),
                    reason: reason.to_string(),
                    error: crate::domain::SendFailure::local_reason(reason),
                }));
                progressed = true;
            }
            InFlightReconcileDecision::SynthesizeAck { snapshot } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
                    ack: Box::new(crate::infrastructure::protocol::send_ack::synthetic_ack(
                        &entry.client_msg_id,
                        &snapshot,
                    )),
                }));
                progressed = true;
            }
        }
    }

    Ok(progressed)
}

async fn try_send_next(st: &mut QueueState) -> Result<()> {
    if st.paused_since_ms.is_some() {
        // 链路不可用：消息已持久化并乐观上屏，等恢复后再派发。
        return Ok(());
    }
    loop {
        let current_limit = st.adaptive_window.current();
        let available = current_limit.saturating_sub(st.in_flight.len() + st.pending_commits.len());
        if available == 0 {
            debug!(
                window = current_limit,
                in_flight = st.in_flight.len(),
                awaiting_durable = st.awaiting_durable.len(),
                "reliable queue window full; nothing dispatched"
            );
            return Ok(());
        }
        let mut excluded = st.in_flight.keys().cloned().collect::<Vec<_>>();
        excluded.extend(st.awaiting_durable.keys().cloned());
        excluded.extend(st.retry_backoff.keys().cloned());
        excluded.extend(st.pending_commits.keys().cloned());
        let entries = st
            .pending_reader
            .list_oldest_excluding(&excluded, available)
            .await?;
        if entries.is_empty() {
            debug!(
                window = current_limit,
                in_flight = st.in_flight.len(),
                awaiting_durable = st.awaiting_durable.len(),
                available,
                "reliable queue found no dispatchable pending entry"
            );
            return Ok(());
        }
        debug!(
            window = current_limit,
            in_flight = st.in_flight.len(),
            picked = entries.len(),
            "reliable queue picked pending entries"
        );

        let connected_user_id = st.current_user_id.read().await.clone();
        let entry_ids = entries
            .iter()
            .map(|entry| entry.client_msg_id.clone())
            .collect::<Vec<_>>();
        let local_snapshots = match st.message_store.get_by_client_msg_ids(&entry_ids).await {
            Ok(messages) => messages
                .iter()
                .map(|message| {
                    (
                        message.client_msg_id.clone(),
                        DeliveryLocalSnapshot::from(message),
                    )
                })
                .collect::<HashMap<_, _>>(),
            Err(error) => {
                warn!(%error, "batch load local messages for pending dispatch failed");
                HashMap::new()
            }
        };

        let mut made_progress = false;
        for entry in entries {
            if st.in_flight.len() >= st.adaptive_window.current() {
                return Ok(());
            }
            let retries = st
                .retry_count
                .get(&entry.client_msg_id)
                .copied()
                .unwrap_or(0);
            let local_snapshot = local_snapshots.get(&entry.client_msg_id);
            match MessageDeliveryService::decide_pending_dispatch(
                &connected_user_id,
                &entry.client_msg_id,
                &entry.message.sender_id,
                local_snapshot,
                retries,
                st.max_retries,
            ) {
                PendingDispatchDecision::DropAsCrossAccount { reason } => {
                    debug!(
                        client_msg_id = %entry.client_msg_id,
                        sender_id = %entry.message.sender_id,
                        connected_user_id = %connected_user_id,
                        "reliable queue: drop cross-account pending entry"
                    );
                    mark_send_failed_and_publish(st, &entry, reason).await?;
                    made_progress = true;
                    continue;
                }
                PendingDispatchDecision::DropAsTerminal => {
                    debug!(
                        client_msg_id = %entry.client_msg_id,
                        "reliable queue: drop stale pending entry"
                    );
                    st.pending_writer.pop(&entry.client_msg_id).await?;
                    st.retry_count.remove(&entry.client_msg_id);
                    made_progress = true;
                    continue;
                }
                PendingDispatchDecision::FailMaxRetries { reason } => {
                    mark_send_failed_and_publish(st, &entry, reason).await?;
                    made_progress = true;
                    continue;
                }
                PendingDispatchDecision::SendNow => {}
            }
            if st.writer_tx.capacity() == 0 {
                // 写出任务跟不上：这条和后面的都留在 pending，下一轮仍从最老的取，所以不会乱序。
                // 定时检查每秒都走到这里，所以就算没有回执也会接着发。
                note_writer_full(st);
                return Ok(());
            }
            dispatch_send_attempt(st, entry, retries);
            made_progress = true;
        }
        if !made_progress {
            return Ok(());
        }
    }
}

async fn do_send_one(sender: &PacketSender, entry: &PendingSendVo) -> Result<()> {
    let proto = entry.message.to_proto();
    sender.send_message(&proto, Duration::from_secs(15)).await
}

async fn persist_terminal(
    st: &mut QueueState,
    message: IMMessage,
    events: Vec<SdkEvent>,
) -> Result<()> {
    let client_id = message.client_msg_id.clone();
    match st.outgoing.complete_send(&message).await {
        Ok(applied) => {
            st.pending_commits.remove(&client_id);
            st.retry_count.remove(&client_id);
            if applied {
                if !message.server_id.is_empty() {
                    st.bus.notify_committed(std::slice::from_ref(&message));
                }
                for event in events {
                    st.bus.publish(event);
                }
            }
            Ok(())
        }
        Err(error) => {
            warn!(%error, %client_id, "terminal send commit deferred");
            st.pending_commits.insert(client_id, (message, events));
            Err(error)
        }
    }
}

async fn retry_pending_commits(st: &mut QueueState) {
    for (_, (message, events)) in std::mem::take(&mut st.pending_commits) {
        let _ = persist_terminal(st, message, events).await;
    }
}

/// Send-to-ack latency above this is logged at warn so a slow send stands out in client logs
/// without a metrics backend; normal sends stay at debug.
const SLOW_SEND_LOG_THRESHOLD_MS: u64 = 1000;

fn log_send_latency(client_msg_id: &str, latency_ms: u64, stage: &str) {
    if latency_ms > SLOW_SEND_LOG_THRESHOLD_MS {
        warn!(%client_msg_id, latency_ms, stage, "slow send: ack latency exceeded threshold");
    } else {
        debug!(%client_msg_id, latency_ms, stage, "send ack latency");
    }
}

async fn apply_ack_and_publish(
    st: &mut QueueState,
    entry: &PendingSendVo,
    ack: SendAck,
) -> AckApplyResult {
    if crate::infrastructure::protocol::send_ack::durable_accepted_from_ack(&ack).is_some() {
        let latency_ms = id::now_millis().saturating_sub(entry.enqueued_at_ms);
        st.metrics
            .histogram("reliable_queue.send_ack_latency_ms", latency_ms as f64);
        log_send_latency(&ack.client_msg_id, latency_ms, "durable");
        note_send_success(st);
        let msg =
            crate::infrastructure::protocol::send_ack::mark_sent_from_ack(&entry.message, &ack);
        let _ = persist_terminal(
            st,
            msg,
            vec![SdkEvent::Message(MessageEvent::SendAck {
                ack: Box::new(ack),
            })],
        )
        .await;
        return AckApplyResult::Terminal;
    }
    if crate::infrastructure::protocol::send_ack::accepted_from_ack(&ack).is_some() {
        let latency_ms = id::now_millis().saturating_sub(entry.enqueued_at_ms);
        st.metrics.histogram(
            "reliable_queue.server_accepted_latency_ms",
            latency_ms as f64,
        );
        log_send_latency(&ack.client_msg_id, latency_ms, "accepted");
        note_send_success(st);
        st.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
            ack: Box::new(ack),
        }));
        return AckApplyResult::AwaitDurable;
    }
    if crate::infrastructure::protocol::send_ack::is_retryable_ack_error(&ack) {
        let retries = st.retry_count.get(&ack.client_msg_id).copied().unwrap_or(0);
        if let RetryDecision::Retry { next_retry_count } =
            MessageDeliveryService::decide_retryable_ack_error(retries, st.max_retries)
        {
            schedule_retry_after_backoff(st, entry, &ack, next_retry_count);
            return AckApplyResult::RetryScheduled;
        }
    }
    let failed_msg = MessageDeliveryService::mark_failed(&entry.message);
    let reason = crate::infrastructure::protocol::send_ack::error_message_from_ack(&ack)
        .unwrap_or_else(|| "send ack missing accepted result".to_string());
    let error = crate::infrastructure::protocol::send_ack::send_failure_from_ack(&ack)
        .unwrap_or_else(|| crate::domain::SendFailure::local_reason(&reason));
    let client_msg_id = ack.client_msg_id.clone();
    let events = vec![
        SdkEvent::Message(MessageEvent::SendAck { ack: Box::new(ack) }),
        SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id,
            reason,
            error,
        }),
    ];
    let _ = persist_terminal(st, failed_msg, events).await;
    AckApplyResult::Terminal
}

/// 服务端暂时性拒绝（见 [`crate::infrastructure::protocol::send_ack::is_retryable_ack_error`]）：消息保持发送中、
/// 留在 pending 里，退避后用同一个 `client_msg_id` 重发。不发 SendAck/SendFailed 事件——
/// 对应用来说这条消息还在发送中，没有失败。
fn schedule_retry_after_backoff(
    st: &mut QueueState,
    entry: &PendingSendVo,
    ack: &SendAck,
    next_retry_count: u32,
) {
    let (min_ms, max_ms) =
        MessageDeliveryService::retryable_ack_backoff_bounds_ms(next_retry_count);
    let backoff_ms = if min_ms == max_ms {
        min_ms
    } else {
        rand::thread_rng().gen_range(min_ms..=max_ms)
    };
    let error_code = match ack.result.as_ref() {
        Some(flare_proto::common::send_ack::Result::Error(error)) => error.code,
        _ => 0,
    };
    st.metrics.counter_with_labels(
        "reliable_queue.send_retry_total",
        &[MetricLabel::new("reason", "retryable_ack_error")],
        1,
    );
    note_send_congestion(st, "retryable_ack_error");
    st.retry_count
        .insert(entry.client_msg_id.clone(), next_retry_count);
    st.retry_backoff
        .insert(entry.client_msg_id.clone(), next_retry_count);
    warn!(
        client_msg_id = %entry.client_msg_id,
        error_code,
        retries = next_retry_count,
        max_retries = st.max_retries,
        backoff_ms,
        "send rejected for now by the server; resending the same message after backoff"
    );
    let command_tx = st.command_tx.clone();
    let client_msg_id = entry.client_msg_id.clone();
    let _ = spawn_background_task(async move {
        delay(Duration::from_millis(backoff_ms)).await;
        let _ = command_tx
            .send(QueueCommand::RetryBackoffElapsed {
                client_msg_id,
                retries: next_retry_count,
            })
            .await;
    });
}

fn ack_matches_conversation(ack: &SendAck, conversation: &str) -> bool {
    ack.conversation_id == conversation
        || (ack.conversation_id.is_empty()
            && crate::infrastructure::protocol::send_ack::error_message_from_ack(ack).is_some())
}

// A false result suppresses publication of a receipt for another conversation.
async fn apply_orphan_durable_ack(st: &mut QueueState, ack: &SendAck) -> Result<bool> {
    let client_msg_id = ack.client_msg_id.trim();
    if client_msg_id.is_empty() {
        return Ok(true);
    }
    let Some(local) = st.message_store.get_by_client_msg_id(client_msg_id).await? else {
        return Ok(true);
    };
    if !ack_matches_conversation(ack, &local.conversation_id) {
        return Ok(false);
    }
    let Some(accepted) = crate::infrastructure::protocol::send_ack::durable_accepted_from_ack(ack)
    else {
        return Ok(true);
    };
    if !orphan_durable_ack_should_update(&local, client_msg_id, accepted.conversation_seq) {
        return Ok(true);
    }
    let msg = crate::infrastructure::protocol::send_ack::mark_sent_from_ack(&local, ack);
    if let Err(error) = st.outgoing.complete_send(&msg).await {
        st.pending_commits.insert(
            client_msg_id.to_owned(),
            (
                msg,
                vec![SdkEvent::Message(MessageEvent::SendAck {
                    ack: Box::new(ack.clone()),
                })],
            ),
        );
        return Err(error);
    }
    st.bus.notify_committed(std::slice::from_ref(&msg));
    Ok(true)
}

fn orphan_durable_ack_should_update(local: &IMMessage, client_msg_id: &str, ack_seq: u64) -> bool {
    let pending_like = local.server_id == client_msg_id
        || local.local_state.is_local
        || local.local_state.sending
        || local.status < MessageStatus::Sent as i32;
    pending_like || local.conversation_seq == 0 || ack_seq > local.conversation_seq
}

#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../../../tests/unit/runtime/reliable_queue/actor/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/reliable_queue/actor/adaptive_window_tests.rs"]
mod adaptive_window_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/reliable_queue/actor/unsent_resend_tests.rs"]
mod unsent_resend_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/reliable_queue/actor/stall_probe_tests.rs"]
mod stall_probe_tests;
