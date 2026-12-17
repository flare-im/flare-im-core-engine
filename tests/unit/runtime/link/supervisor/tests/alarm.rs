//! 平台闹钟唤醒（`lifecycle.wake`）：心跳到期才验活，链路不在照推送唤醒连上，答复下次叫醒的时长。

use super::*;
use crate::domain::link::model::{LinkPolicy, WakeResult};

/// 后台间隔比验活窗口还短：闹钟一来心跳就到期。
const DUE_POLICY: LinkPolicy = LinkPolicy {
    heartbeat: LinkHeartbeat {
        interval: Duration::from_secs(1),
        timeout: Duration::from_secs(2),
        background_interval: Duration::from_secs(1),
    },
    race_stagger: Duration::from_millis(300),
    allow_resident_link: true,
};

/// 默认接入策略的后台间隔。
const BACKGROUND_MS: u64 = 120_000;

async fn online(platform: &str, policy: Option<LinkPolicy>) -> Harness {
    let mut h = harness_on(platform);
    if let Some(policy) = policy {
        h.link.connection().set_link_policy(policy).unwrap();
    }
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    h
}

/// Android 在线后进后台（保留链路）。
async fn background(policy: Option<LinkPolicy>) -> Harness {
    let h = online("android", policy).await;
    h.link.app_state(false).await;
    h
}

/// 闹钟唤醒放到别的任务里等，测试同时驱动链路。
fn alarm(h: &Harness, budget: Duration) -> tokio::task::JoinHandle<WakeResult> {
    let link = h.link.clone();
    tokio::spawn(async move { link.alarm_wake(budget).await })
}

async fn answered_at_once(h: &Harness) -> WakeResult {
    tokio::time::timeout(
        Duration::from_millis(500),
        h.link.alarm_wake(Duration::from_secs(10)),
    )
    .await
    .expect("answers at once")
}

/// 掉线并且连不上：链路停在重连里。
async fn lose_unreachable(h: &mut Harness) {
    h.driver.set_unreachable(true);
    h.lose(h.current_epoch(), DisconnectReason::HeartbeatTimeout);
    h.wait_status("the backoff", SHORT, |status| {
        status.phase == ConnectionPhase::Reconnecting && status.next_retry_at.is_some()
    })
    .await;
}

#[tokio::test]
async fn wake_in_foreground_returns_no_next_wake() {
    let h = online("android", None).await;

    let result = answered_at_once(&h).await;
    assert_eq!(
        result,
        WakeResult {
            online: true,
            next_wake_in_ms: None
        }
    );
    assert_eq!(h.driver.probes(), 0);
}

/// iOS 后台把链路交给推送通道：不连、不验活，平台不用再叫醒。
#[tokio::test]
async fn wake_on_a_parking_platform_returns_no_next_wake() {
    let h = online("ios", None).await;
    h.link.app_state(false).await;
    h.wait_driver("parking", SHORT, |driver| {
        driver.closes().contains(&"parked")
    })
    .await;

    let result = answered_at_once(&h).await;
    assert_eq!(result.next_wake_in_ms, None);
    assert!(!result.online);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(h.driver.opened().len(), 1, "闹钟不连托管的链路");
}

#[tokio::test]
async fn wake_without_a_session_returns_no_next_wake() {
    let h = harness_on("android");
    h.link.app_state(false).await;

    let result = answered_at_once(&h).await;
    assert_eq!(result, WakeResult::default());
    assert!(h.driver.opened().is_empty());
}

/// 刚补完同步：心跳没到期，不发包，答复剩下的后台间隔。
#[tokio::test]
async fn wake_before_the_beat_is_due_sends_nothing_and_returns_the_remaining_interval() {
    let h = background(None).await;

    let result = answered_at_once(&h).await;
    assert!(result.online);
    let next = result
        .next_wake_in_ms
        .expect("a next wake in the background");
    assert!(
        next > BACKGROUND_MS - 10_000 && next <= BACKGROUND_MS,
        "remaining interval {next}"
    );
    assert_eq!(h.driver.probes(), 0);
}

/// 心跳到期：立即验活，等到 PONG 才答复（不等验活窗口过去）。
#[tokio::test]
async fn wake_when_the_beat_is_due_probes_and_answers_after_the_pong() {
    let h = background(Some(DUE_POLICY)).await;

    let answer = alarm(&h, Duration::from_secs(10));
    h.wait_driver("the probe", SHORT, |driver| driver.probes() == 1)
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!answer.is_finished(), "等 PONG");

    h.link.signals().send(LinkSignal::Beat {
        epoch: h.current_epoch(),
    });
    let result = tokio::time::timeout(Duration::from_secs(1), answer)
        .await
        .expect("answers on the pong")
        .unwrap();
    assert!(result.online);
    assert!(result.next_wake_in_ms.is_some_and(|next| next > 0));
    assert_eq!(h.driver.probes(), 1);
}

/// 验活判死：照常立即重连一轮，新连接补完同步就答复在线。
#[tokio::test]
async fn wake_whose_probe_dies_reconnects_within_the_budget() {
    let h = background(Some(DUE_POLICY)).await;

    let answer = alarm(&h, Duration::from_secs(10));
    h.wait_driver("the probe", SHORT, |driver| driver.probes() == 1)
        .await;
    h.lose(h.current_epoch(), DisconnectReason::HeartbeatTimeout);
    let result = tokio::time::timeout(SHORT, answer)
        .await
        .expect("answers once the new link synced")
        .unwrap();
    assert!(result.online);
    assert_eq!(h.driver.opened().len(), 2);
    assert_eq!(h.driver.link_ups().len(), 2);
    assert!(h.driver.closes().is_empty(), "保留链路的平台不关");
}

/// 链路不在：等它连上并补完同步才答复。
#[tokio::test]
async fn wake_with_the_link_down_waits_for_the_sync() {
    let mut h = background(None).await;
    lose_unreachable(&mut h).await;
    let opened = h.driver.opened().len();
    h.driver.set_unreachable(false);
    let gate = h.driver.hold_link_up();

    let answer = alarm(&h, Duration::from_secs(20));
    h.wait_driver("the reconnect", Duration::from_secs(10), |driver| {
        driver.opened().len() > opened
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!answer.is_finished(), "等补完同步");

    gate.add_permits(1);
    let result = tokio::time::timeout(SHORT, answer)
        .await
        .expect("answers once synced")
        .unwrap();
    assert!(result.online);
    let next = result
        .next_wake_in_ms
        .expect("a next wake in the background");
    assert!(next > BACKGROUND_MS - 10_000 && next <= BACKGROUND_MS);
}

/// 什么都没等到（连不上）：预算用完答复不在线，下次按完整的后台间隔叫醒。
#[tokio::test]
async fn wake_answers_by_the_budget_when_nothing_settles() {
    let mut h = background(None).await;
    lose_unreachable(&mut h).await;

    let started = tokio::time::Instant::now();
    let result = tokio::time::timeout(SHORT, h.link.alarm_wake(Duration::from_millis(800)))
        .await
        .expect("answers by the budget");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(700),
        "answered after {waited:?}"
    );
    assert_eq!(
        result,
        WakeResult {
            online: false,
            next_wake_in_ms: Some(BACKGROUND_MS)
        }
    );
}
