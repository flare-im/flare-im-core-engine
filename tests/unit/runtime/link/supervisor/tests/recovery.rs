//! 断线后的恢复节奏：已上线的连接失败立即重连，退避里有消息在等时不等原定时刻。

use super::*;
use crate::runtime::link::failover::FIRST_ROUND_JITTER_MS;

async fn online(platform: &str) -> Harness {
    let mut h = harness_on(platform);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    while h.rx.try_recv().is_ok() {}
    h
}

/// 收下状态直到 `phase`，返回途中每个状态（含它）。
async fn statuses_until(h: &mut Harness, phase: ConnectionPhase) -> Vec<ConnectionStatus> {
    let mut seen = Vec::new();
    loop {
        let status = h.wait_status("the next status", SHORT, |_| true).await;
        let done = status.phase == phase;
        seen.push(status);
        if done {
            return seen;
        }
    }
}

/// 心跳判死、对端关闭、读写出错：不先退避，立即开一轮，对外先报 switching；全程不出 reconnecting。
#[tokio::test]
async fn a_failed_link_reconnects_at_once_as_switching() {
    for reason in [
        DisconnectReason::HeartbeatTimeout,
        DisconnectReason::PeerClosed {
            detail: "closed".into(),
        },
        DisconnectReason::TransportError {
            detail: "reset".into(),
        },
    ] {
        let mut h = online("pc").await;
        let lost = tokio::time::Instant::now();
        h.lose(h.current_epoch(), reason.clone());
        let seen = statuses_until(&mut h, ConnectionPhase::Online).await;
        assert_eq!(seen[0].phase, ConnectionPhase::Switching, "{reason:?}");
        assert_eq!(seen[0].reason.as_deref(), Some("failure"));
        assert!(
            seen.iter()
                .all(|status| status.phase != ConnectionPhase::Reconnecting),
            "{seen:?}"
        );
        assert!(
            lost.elapsed() < Duration::from_millis(FIRST_ROUND_JITTER_MS + 300),
            "back online in {:?}",
            lost.elapsed()
        );
        assert_eq!(h.driver.opened().len(), 2);
        assert!(matches!(
            h.driver.link_ups().last(),
            Some(LinkUp::Reconnected {
                lost_at_ms: Some(_)
            })
        ));
    }
}

/// 闪断：立即重连上线后 10 s 内又断，不再立即开一轮，直接按退避等（对外 reconnecting）。
#[tokio::test]
async fn a_link_that_drops_again_within_ten_seconds_backs_off() {
    let mut h = online("pc").await;
    h.lose(h.current_epoch(), DisconnectReason::HeartbeatTimeout);
    let seen = statuses_until(&mut h, ConnectionPhase::Online).await;
    assert_eq!(seen[0].phase, ConnectionPhase::Switching);

    h.lose(h.current_epoch(), DisconnectReason::HeartbeatTimeout);
    let first = h.wait_status("the next status", SHORT, |_| true).await;
    assert_eq!(first.phase, ConnectionPhase::Reconnecting, "{first:?}");
    assert!(first.next_retry_at.unwrap() - now_ms() > 500);
    assert_eq!(h.driver.opened().len(), 2, "no second immediate round");
}

/// 立即开的那一轮在同一次恢复里就是第 1 轮：switching 与之后的 reconnecting 都报 1，不在同一毫秒从 0 跳到 1。
#[tokio::test]
async fn the_immediate_round_is_attempt_one_throughout() {
    let mut h = online("pc").await;
    h.driver.set_unreachable(true);
    h.lose(h.current_epoch(), DisconnectReason::HeartbeatTimeout);
    let seen = statuses_until(&mut h, ConnectionPhase::Reconnecting).await;
    assert!(
        seen.iter().all(|status| status.attempt == 1),
        "{:?}",
        seen.iter()
            .map(|status| (status.phase, status.attempt))
            .collect::<Vec<_>>()
    );
}

/// 立即开的那一轮也没连上：这时才按退避等，对外 reconnecting、第 1 轮。
#[tokio::test]
async fn only_a_failed_first_round_backs_off() {
    let mut h = online("pc").await;
    h.driver.set_unreachable(true);
    h.lose(h.current_epoch(), DisconnectReason::HeartbeatTimeout);
    let seen = statuses_until(&mut h, ConnectionPhase::Reconnecting).await;
    assert_eq!(seen[0].phase, ConnectionPhase::Switching);
    let backoff = seen.last().unwrap();
    assert_eq!(backoff.attempt, 1);
    let wait = backoff.next_retry_at.unwrap() - now_ms();
    assert!(
        wait > 500 && wait <= i64::from(CONNECTION_BACKOFF.base_ms) * 3,
        "the first backoff is in [base, 3·base]: {wait} ms"
    );
    assert_eq!(
        h.driver.opened().len(),
        2,
        "one immediate round, then the wait"
    );
}

/// 不结束会话的踢线（同设备替换）照旧先退避：立即重连可能把替换它的那条连接踢掉。
#[tokio::test]
async fn a_kick_that_keeps_the_session_still_backs_off() {
    let mut h = online("pc").await;
    h.lose(
        h.current_epoch(),
        DisconnectReason::Kicked {
            reason: "REPLACED".into(),
            ends_session: false,
        },
    );
    let first = h.wait_status("the first status", SHORT, |_| true).await;
    assert_eq!(first.phase, ConnectionPhase::Reconnecting);
    assert!(first.next_retry_at.unwrap() - now_ms() > 500);
    assert_eq!(h.driver.opened().len(), 1);
}

/// 前台退避中有消息进了发件箱：不等原定的时刻，立即开一轮。
#[tokio::test]
async fn a_message_waiting_in_the_outbox_starts_a_round_at_once() {
    let mut h = harness();
    h.driver.set_unreachable(true);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    let backoff = h.wait_phase(ConnectionPhase::Reconnecting, SHORT).await;
    let ahead = backoff.next_retry_at.unwrap() - now_ms();
    assert!(
        ahead > 800,
        "the backoff waits at least a second: {ahead} ms"
    );

    h.driver.set_unreachable(false);
    h.outbox.notify_one();
    h.wait_phase(ConnectionPhase::Online, Duration::from_millis(500))
        .await;
    assert_eq!(h.driver.opened().len(), 2);
}

/// 后台没人在等、服务端要求等（过载）：发件箱的通知不打断原来的等待。
#[tokio::test]
async fn the_outbox_does_not_hurry_a_background_or_overloaded_wait() {
    let h = harness();
    h.link.app_state(false).await;
    h.driver.set_unreachable(true);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_driver("a background backoff", SHORT, |_| {
        h.link.status().phase == ConnectionPhase::Reconnecting
    })
    .await;
    h.outbox.notify_one();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        h.driver.opened().len(),
        1,
        "the background keeps its backoff"
    );

    let mut h = harness();
    h.driver.script([Err(rejected(
        ErrorCode::Overloaded,
        "OVERLOADED",
        Some(2_000),
    ))]);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    let overloaded = h
        .wait_phase(ConnectionPhase::ServiceUnavailable, SHORT)
        .await;
    assert_eq!(overloaded.reason.as_deref(), Some("overloaded"));
    h.outbox.notify_one();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.driver.opened().len(), 1, "the server's wait is kept");
}
