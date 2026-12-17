use super::{
    AdaptiveInFlightWindow, InFlightSend, LinkProbe, QueueState, SEND_STALL_PROBE_MIN_INTERVAL,
    SendJob, SendStallProbeGate, WRITER_FULL_WARN_INTERVAL_MS, check_timeout,
    dispatch_send_attempt, enqueue_message, note_writer_full, probe_link_if_send_stalled,
    try_send_next,
};
use crate::domain::IMMessage;
use crate::domain::PendingSendVo;
use crate::events::EventBus;
use crate::extension::metrics::MetricsRecorder;
use crate::infrastructure::persistence::in_memory_im_provider;
use crate::infrastructure::transport::socket::PacketSender;
use crate::runtime::executor::now_millis;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, RwLock, mpsc, oneshot};

const STALL_MS: u64 = crate::runtime::link::liveness::SEND_STALL_FLOOR.as_millis() as u64;
const WINDOW_MS: u64 = SEND_STALL_PROBE_MIN_INTERVAL.as_millis() as u64;

/// 数验活请求（第一个）与「有消息在等」的通知（第二个）。
#[derive(Default)]
struct CountingProbe(AtomicUsize, AtomicUsize);

impl CountingProbe {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    fn waiting(&self) -> usize {
        self.1.load(Ordering::SeqCst)
    }
}

impl LinkProbe for CountingProbe {
    fn request_probe(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    fn outbox_waiting(&self) {
        self.1.fetch_add(1, Ordering::SeqCst);
    }
}

fn queue_state(probe: Arc<CountingProbe>) -> QueueState {
    let stores = in_memory_im_provider();
    let (pending_reader, pending_writer) = stores.pending_sends().expect("pending sends");
    let (command_tx, _command_rx) = mpsc::channel(8);
    QueueState {
        uploads: Default::default(),
        outgoing: stores.outgoing.clone().unwrap(),
        pending_reader,
        pending_writer,
        command_tx,
        sender: Arc::new(PacketSender::new(Arc::new(Mutex::new(None)))),
        message_store: stores.messages.clone(),
        current_user_id: Arc::new(RwLock::new("u1".to_string())),
        bus: EventBus::new(),
        timeout_duration: Duration::from_secs(10),
        max_retries: 3,
        max_in_flight: 32,
        adaptive_window: AdaptiveInFlightWindow::new(32),
        in_flight: HashMap::new(),
        awaiting_durable: HashMap::new(),
        retry_count: HashMap::new(),
        retry_backoff: HashMap::new(),
        pending_commits: HashMap::new(),
        metrics: MetricsRecorder::disabled(),
        link_probe: Some(probe),
        stall_probe_gate: SendStallProbeGate::default(),
        paused_since_ms: None,
        last_enqueued_at_ms: 0,
        writer_tx: mpsc::channel(1).0,
        writer_full_warned_at_ms: 0,
        dispatch_generation: tokio::sync::watch::channel(0).0,
    }
}

fn pending_entry(client_msg_id: &str, enqueued_at_ms: u64) -> PendingSendVo {
    let message = IMMessage {
        client_msg_id: client_msg_id.to_string(),
        conversation_id: "conv-writer".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    PendingSendVo {
        client_msg_id: client_msg_id.to_string(),
        conversation_id: "conv-writer".to_string(),
        message,
        enqueued_at_ms,
    }
}

/// 写出任务收下队列里的帧，每条都算回执到了。返回写出的顺序。
async fn drain_and_ack(st: &mut QueueState, jobs: &mut mpsc::Receiver<SendJob>) -> Vec<String> {
    let mut written = Vec::new();
    while let Ok(job) = jobs.try_recv() {
        let client_msg_id = job.entry.client_msg_id;
        st.in_flight.remove(&client_msg_id);
        st.pending_writer.pop(&client_msg_id).await.expect("pop");
        written.push(client_msg_id);
    }
    written
}

/// 写出队列满时新消息不进 in_flight，也不丢：留在 pending，腾出位置后仍从最老的发，每条一次。
#[tokio::test]
async fn a_full_writer_holds_new_sends_and_keeps_their_order() {
    let mut st = queue_state(Arc::new(CountingProbe::default()));
    let (writer, mut jobs) = mpsc::channel(2);
    st.writer_tx = writer;
    let ids = ["m0", "m1", "m2", "m3", "m4"];
    for (index, client_msg_id) in ids.iter().enumerate() {
        let entry = pending_entry(client_msg_id, 1_000 + index as u64);
        st.pending_writer.push(entry).await.expect("push");
    }

    try_send_next(&mut st).await.expect("dispatch");

    assert_eq!(st.in_flight.len(), 2, "only what the writer has room for");
    assert_eq!(st.pending_reader.list().await.expect("list").len(), 5);
    assert!(st.writer_full_warned_at_ms > 0);

    let mut written = Vec::new();
    for _ in 0..ids.len() {
        written.extend(drain_and_ack(&mut st, &mut jobs).await);
        try_send_next(&mut st).await.expect("dispatch");
    }

    assert_eq!(written, ids, "oldest first, each exactly once");
    assert!(st.in_flight.is_empty());
    assert!(st.pending_reader.list().await.expect("list").is_empty());
}

/// 写出任务一直不动时，定时检查不会把还没派发的新消息判超时，腾出位置就接着发。
#[tokio::test]
async fn the_timer_picks_held_sends_up_without_any_ack() {
    let mut st = queue_state(Arc::new(CountingProbe::default()));
    let (writer, mut jobs) = mpsc::channel(1);
    st.writer_tx = writer;
    for (index, client_msg_id) in ["m0", "m1"].iter().enumerate() {
        let entry = pending_entry(client_msg_id, 1_000 + index as u64);
        st.pending_writer.push(entry).await.expect("push");
    }
    try_send_next(&mut st).await.expect("dispatch");
    assert_eq!(jobs.try_recv().expect("oldest").entry.client_msg_id, "m0");
    assert!(!st.in_flight.contains_key("m1"));

    check_timeout(&mut st).await.expect("tick");

    let held = jobs.try_recv().expect("the tick dispatches it");
    assert_eq!(held.entry.client_msg_id, "m1");
    assert_eq!(held.retries, 0, "being held costs no retry");
}

/// 重试碰上队列满：条目不丢，留在 in_flight，到期由超时路径再发一次，`client_msg_id` 不变。
#[tokio::test]
async fn a_retry_with_no_room_stays_in_flight_for_the_timeout_path() {
    let mut st = queue_state(Arc::new(CountingProbe::default()));
    let (writer, mut jobs) = mpsc::channel(1);
    st.writer_tx = writer;
    let entry = pending_entry("m0", 1_000);
    st.pending_writer.push(entry.clone()).await.expect("push");
    dispatch_send_attempt(&mut st, pending_entry("filler", 999), 0);
    st.retry_count.insert("m0".to_string(), 1);

    dispatch_send_attempt(&mut st, entry, 1);

    assert!(st.in_flight.contains_key("m0"));
    assert_eq!(
        jobs.try_recv().expect("filler").entry.client_msg_id,
        "filler"
    );
    assert!(jobs.try_recv().is_err(), "the retry found no room");

    st.in_flight.get_mut("m0").expect("in flight").deadline_ms = 0;
    check_timeout(&mut st).await.expect("tick");

    let retry = jobs.try_recv().expect("the timeout path sends it again");
    assert_eq!(retry.entry.client_msg_id, "m0");
    assert_eq!(retry.retries, 2);
    assert!(jobs.try_recv().is_err(), "exactly one more attempt");
    assert_eq!(st.pending_reader.list().await.expect("list").len(), 1);
}

#[test]
fn the_writer_full_warning_is_rate_limited() {
    let mut st = queue_state(Arc::new(CountingProbe::default()));

    note_writer_full(&mut st);
    let first = st.writer_full_warned_at_ms;
    assert!(first > 0);
    note_writer_full(&mut st);
    assert_eq!(st.writer_full_warned_at_ms, first);

    st.writer_full_warned_at_ms = first - WRITER_FULL_WARN_INTERVAL_MS;
    note_writer_full(&mut st);
    assert!(st.writer_full_warned_at_ms >= first);
}

fn in_flight(st: &mut QueueState, client_msg_id: &str, sent_ago_ms: u64, send_failed: bool) {
    let now = now_millis();
    let message = IMMessage {
        client_msg_id: client_msg_id.to_string(),
        conversation_id: "conv-stall".to_string(),
        ..Default::default()
    };
    st.in_flight.insert(
        client_msg_id.to_string(),
        InFlightSend {
            entry: PendingSendVo {
                client_msg_id: client_msg_id.to_string(),
                conversation_id: "conv-stall".to_string(),
                message,
                enqueued_at_ms: now,
            },
            deadline_ms: now + 10_000,
            sent_at_ms: now.saturating_sub(sent_ago_ms),
            send_failed,
        },
    );
}

/// 5 s 没回执才验活；验过之后 30 s 内不再验，也不为验活之前发出的尝试再验。
#[test]
fn gate_waits_for_the_stall_and_debounces() {
    let mut gate = SendStallProbeGate::default();
    let t0 = 1_000_000;
    assert!(!gate.should_probe(t0 + STALL_MS - 1, STALL_MS, [t0]));
    assert!(gate.should_probe(t0 + STALL_MS, STALL_MS, [t0]));
    gate.record_probe(t0 + STALL_MS);

    // 同一窗口内：新的卡住的尝试也不再验
    let later = t0 + STALL_MS + 1_000;
    assert!(!gate.should_probe(later + STALL_MS, STALL_MS, [t0, later]));
    // 窗口过后：验活之前发出的那条不算，验活之后发出且卡住的算
    let after_window = t0 + STALL_MS + WINDOW_MS;
    assert!(!gate.should_probe(after_window, STALL_MS, [t0]));
    assert!(gate.should_probe(after_window, STALL_MS, [later]));
}

/// 到点即查：下一次验活时刻与 `should_probe` 同一判据——到那一刻才验、到了就验。
#[test]
fn the_next_due_moment_matches_the_gate() {
    let mut gate = SendStallProbeGate::default();
    assert_eq!(gate.next_due_ms(STALL_MS, std::iter::empty()), None);
    let t0 = 1_000_000;
    let due = gate.next_due_ms(STALL_MS, [t0 + 300, t0]).unwrap();
    assert_eq!(due, t0 + STALL_MS);
    assert!(!gate.should_probe(due - 1, STALL_MS, [t0 + 300, t0]));
    assert!(gate.should_probe(due, STALL_MS, [t0 + 300, t0]));

    gate.record_probe(due);
    // 验活之前发出的不再算；之后发出的要等满停滞时长，且不早于去抖间隔。
    assert_eq!(gate.next_due_ms(STALL_MS, [t0]), None);
    let later = due + 10;
    let next = gate.next_due_ms(STALL_MS, [t0, later]).unwrap();
    assert_eq!(next, due + WINDOW_MS);
    assert!(!gate.should_probe(next - 1, STALL_MS, [t0, later]));
    assert!(gate.should_probe(next, STALL_MS, [t0, later]));
}

/// 换了新连接：旧连接上的尝试不再触发验活，新连接上卡住的尝试立即可以触发，不受旧窗口限制。
#[test]
fn gate_restarts_on_a_new_connection() {
    let mut gate = SendStallProbeGate::default();
    let t0 = 1_000_000;
    gate.record_probe(t0 + STALL_MS);
    let reconnected = t0 + STALL_MS + 2_000;
    gate.on_new_connection(reconnected);

    assert!(!gate.should_probe(reconnected + STALL_MS, STALL_MS, [t0 + STALL_MS + 1]));
    assert!(gate.should_probe(reconnected + STALL_MS, STALL_MS, [reconnected]));
}

/// 一批卡住的消息只验一次；没交给传输层（未连接、写失败）的尝试不算；回执及时的不验。
#[tokio::test]
async fn one_probe_for_a_batch_of_unanswered_sends() {
    let probe = Arc::new(CountingProbe::default());
    let mut st = queue_state(probe.clone());

    in_flight(&mut st, "fresh", 1_000, false);
    probe_link_if_send_stalled(&mut st);
    assert_eq!(
        probe.count(),
        0,
        "sent 1 s ago: still within a normal round trip"
    );

    in_flight(&mut st, "never-left", STALL_MS + 3_000, true);
    probe_link_if_send_stalled(&mut st);
    assert_eq!(
        probe.count(),
        0,
        "an attempt that never reached the transport says nothing about the connection"
    );

    in_flight(&mut st, "stalled-1", STALL_MS + 1_000, false);
    in_flight(&mut st, "stalled-2", STALL_MS + 2_000, false);
    for _ in 0..5 {
        probe_link_if_send_stalled(&mut st);
    }
    assert_eq!(probe.count(), 1, "one probe for the whole stalled batch");
}

/// 没装验活出口（如单测里的队列）时不做这项检查。
#[tokio::test]
async fn no_probe_without_a_link_probe() {
    let probe = Arc::new(CountingProbe::default());
    let mut st = queue_state(probe.clone());
    st.link_probe = None;
    in_flight(&mut st, "stalled", STALL_MS + 1_000, false);
    probe_link_if_send_stalled(&mut st);
    assert_eq!(probe.count(), 0);
    assert_eq!(st.stall_probe_gate.last_probe_ms, None);
}

/// 链路断开（队列暂停）时入队：告诉链路有消息在等；链路在时不打扰它。
#[tokio::test]
async fn an_enqueue_while_paused_tells_the_link() {
    let probe = Arc::new(CountingProbe::default());
    let mut st = queue_state(probe.clone());
    let (writer, _jobs) = mpsc::channel(8);
    st.writer_tx = writer;
    let message = |client_msg_id: &str| IMMessage {
        client_msg_id: client_msg_id.to_string(),
        conversation_id: "conv-outbox".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };

    let (resp, accepted) = oneshot::channel();
    enqueue_message(&mut st, message("m0"), super::SendStage::Ready, resp)
        .await
        .expect("enqueue");
    assert!(accepted.await.expect("answered").is_ok());
    assert_eq!(probe.waiting(), 0, "the link is up");

    st.paused_since_ms = Some(now_millis());
    let (resp, accepted) = oneshot::channel();
    enqueue_message(&mut st, message("m1"), super::SendStage::Ready, resp)
        .await
        .expect("enqueue");
    assert!(accepted.await.expect("answered").is_ok());
    assert_eq!(probe.waiting(), 1);
}
