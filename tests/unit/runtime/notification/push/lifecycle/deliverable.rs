use super::*;

/// 登录、给权限、登记一个 FCM 令牌，服务端答复带上 `deliverable`。
async fn registered(f: &Fixture, deliverable: Option<bool>) -> PushLifecycle {
    f.model.lock().unwrap().deliverable = deliverable;
    let lifecycle = PushLifecycle::default();
    f.attach(&lifecycle, "alice", Arc::new(AtomicU64::new(1)))
        .await
        .unwrap();
    lifecycle.permission(true);
    lifecycle.update(token("OS_PRIVATE")).unwrap();
    assert_eq!(lifecycle.reconcile().await.state, "registered");
    lifecycle
}

fn journal_text(f: &Fixture) -> String {
    let root = f.model.lock().unwrap().journal_root.clone().unwrap();
    std::fs::read_to_string(root.join("push-revocations.json")).unwrap()
}

/// 旧服务端不带这个键：算可投递，日志里也不写。没权限、没会话时推送不可用。
#[tokio::test]
async fn an_old_server_without_deliverable_counts_as_deliverable() {
    let f = Fixture::new().await;
    let lifecycle = PushLifecycle::default();
    assert!(!lifecycle.push_ready(), "before login");
    f.attach(&lifecycle, "alice", Arc::new(AtomicU64::new(1)))
        .await
        .unwrap();
    lifecycle.update(token("OS_PRIVATE")).unwrap();
    lifecycle.reconcile().await;
    assert!(!lifecycle.push_ready(), "without permission");
    lifecycle.permission(true);
    assert_eq!(lifecycle.reconcile().await.state, "registered");
    assert!(lifecycle.push_ready());
    assert!(!journal_text(&f).contains("deliverable"));
}

/// 通道没开或没发布：绑定照常登记，但推送算不可用。
#[tokio::test]
async fn an_undeliverable_channel_is_registered_but_not_push() {
    let f = Fixture::new().await;
    let lifecycle = registered(&f, Some(false)).await;
    assert!(!lifecycle.push_ready());
    assert_eq!(lifecycle.status().registered_providers, 1);
}

/// 每次对账（每次连上都对账）读回一次已确认的绑定：后台开关通道马上反映，不重新登记。
#[tokio::test]
async fn each_reconcile_reads_the_confirmed_binding_again() {
    let f = Fixture::new().await;
    let lifecycle = registered(&f, Some(true)).await;
    assert!(lifecycle.push_ready());
    f.model.lock().unwrap().deliverable = Some(false);
    lifecycle.reconcile().await;
    assert!(!lifecycle.push_ready());
    f.model.lock().unwrap().deliverable = Some(true);
    lifecycle.reconcile().await;
    assert!(lifecycle.push_ready());
    assert_eq!(f.model.lock().unwrap().puts, 1);
}

/// 读回失败（断网）保留原来的值，也不算推送出错。
#[tokio::test]
async fn a_failed_read_keeps_what_was_known_and_is_not_an_error() {
    let f = Fixture::new().await;
    let lifecycle = registered(&f, Some(true)).await;
    {
        let mut m = f.model.lock().unwrap();
        m.deliverable = Some(false);
        m.offline = true;
    }
    let status = lifecycle.reconcile().await;
    assert_eq!(status.state, "registered");
    assert_eq!(status.last_error, None);
    assert!(lifecycle.push_ready());
}

/// 日志记下 `deliverable`：重启登录后读回之前就按它判断。
#[tokio::test]
async fn the_journal_keeps_deliverable_across_a_restart() {
    let f = Fixture::new().await;
    drop(registered(&f, Some(false)).await);
    assert!(journal_text(&f).contains("\"deliverable\":false"));
    f.model.lock().unwrap().offline = true;
    let restarted = PushLifecycle::default();
    f.attach(&restarted, "alice", Arc::new(AtomicU64::new(7)))
        .await
        .unwrap();
    restarted.permission(true);
    assert!(!restarted.push_ready());

    let f = Fixture::new().await;
    drop(registered(&f, Some(true)).await);
    f.model.lock().unwrap().offline = true;
    let restarted = PushLifecycle::default();
    f.attach(&restarted, "alice", Arc::new(AtomicU64::new(7)))
        .await
        .unwrap();
    restarted.permission(true);
    assert!(restarted.push_ready());
}
