use super::*;

pub(super) fn record_queue_health(st: &QueueState) {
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

pub(super) fn note_send_success(st: &mut QueueState) {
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

pub(super) fn note_send_congestion(st: &mut QueueState, reason: &'static str) {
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

/// 离下一次可能要验活还有多久（见 [`SendStallProbeGate::next_due_ms`]）；暂停、没装验活出口、
/// 没有未回执的尝试时为 `None`。
pub(super) fn send_stall_probe_wait(st: &QueueState) -> Option<Duration> {
    if st.paused_since_ms.is_some() || st.link_probe.is_none() {
        return None;
    }
    let due = st.stall_probe_gate.next_due_ms(
        st.in_flight
            .values()
            .filter(|in_flight| !in_flight.send_failed)
            .map(|in_flight| in_flight.sent_at_ms),
    )?;
    Some(Duration::from_millis(due.saturating_sub(now_millis())))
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
pub(super) fn probe_link_if_send_stalled(st: &mut QueueState) {
    if st.paused_since_ms.is_some() {
        return;
    }
    let Some(probe) = st.link_probe.as_ref() else {
        return;
    };
    let now = now_millis();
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
