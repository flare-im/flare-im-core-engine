//! 设备网络的变化：没网先给连接宽限，网络回来立即放开发件箱。

use super::*;
use crate::runtime::link::supervisor::network::NETWORK_LOSS_GRACE_MS;

const GRACE: Duration = Duration::from_millis(NETWORK_LOSS_GRACE_MS as u64);

async fn online() -> Harness {
    let mut h = harness();
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    while h.rx.try_recv().is_ok() {}
    h
}

/// 切网途中系统报了一瞬没网，连接还在：宽限内对外不离开 online，发件箱不停；网络回来只验活。
#[tokio::test]
async fn a_brief_network_loss_keeps_the_link_online() {
    let mut h = online().await;
    h.link.network_changed(false, false).await;
    tokio::time::sleep(GRACE / 2).await;
    assert_eq!(h.link.status().phase, ConnectionPhase::Online);
    assert!(
        h.rx.try_recv().is_err(),
        "no status change inside the grace"
    );
    assert_eq!(h.driver.link_downs(), 0);
    assert!(h.driver.outbox_running());

    h.link.network_changed(true, true).await;
    let probing = h.wait_phase(ConnectionPhase::Online, SHORT).await;
    assert_eq!(probing.quality, Some(LinkQuality::Poor), "probing");
    assert_eq!(h.driver.probes(), 1);
    tokio::time::sleep(GRACE).await;
    assert_eq!(h.driver.link_downs(), 0, "the grace was cancelled");
    assert_eq!(h.link.status().phase, ConnectionPhase::Online);
    assert_eq!(h.driver.opened().len(), 1);
    assert!(h.driver.outbox_running());
}

/// 宽限到了仍没网：挂起（waitingForNetwork），发件箱停下。
#[tokio::test]
async fn a_network_loss_past_the_grace_suspends() {
    let mut h = online().await;
    let lost = tokio::time::Instant::now();
    h.link.network_changed(false, false).await;
    h.wait_phase(ConnectionPhase::WaitingForNetwork, GRACE + SHORT)
        .await;
    assert!(
        lost.elapsed() >= GRACE - Duration::from_millis(50),
        "suspended after {:?}",
        lost.elapsed()
    );
    assert_eq!(h.driver.link_downs(), 1);
    assert!(!h.driver.outbox_running());
}

/// 没有连接可留（正在退避）：没网立即挂起；宽限里连接死了也立即挂起，不开新的一轮。
#[tokio::test]
async fn without_a_link_a_network_loss_suspends_at_once() {
    let mut h = harness();
    h.driver.set_unreachable(true);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Reconnecting, SHORT).await;
    h.link.network_changed(false, false).await;
    h.wait_phase(
        ConnectionPhase::WaitingForNetwork,
        Duration::from_millis(300),
    )
    .await;

    let mut h = online().await;
    h.link.network_changed(false, false).await;
    h.lose(h.current_epoch(), DisconnectReason::HeartbeatTimeout);
    h.wait_phase(
        ConnectionPhase::WaitingForNetwork,
        Duration::from_millis(300),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(FIRST_ROUND_JITTER_MS + 100)).await;
    assert_eq!(h.driver.opened().len(), 1, "no round without a network");
}

/// 网络回来、连接还在：停着的发件箱立即放开，不等验活窗口（5 秒加余量）过完。
#[tokio::test]
async fn the_outbox_resumes_as_soon_as_the_network_returns() {
    let mut h = online().await;
    h.link.network_changed(false, false).await;
    h.wait_phase(ConnectionPhase::WaitingForNetwork, GRACE + SHORT)
        .await;
    assert!(!h.driver.outbox_running());

    h.link.network_changed(true, false).await;
    h.wait_driver(
        "the outbox to resume",
        Duration::from_millis(300),
        |driver| driver.outbox_running(),
    )
    .await;
    assert_eq!(h.driver.link_ups().last(), Some(&LinkUp::Resumed));
    assert_eq!(h.driver.probes(), 1, "the probe runs alongside");
    assert_eq!(h.link.status().quality, Some(LinkQuality::Poor));
}
