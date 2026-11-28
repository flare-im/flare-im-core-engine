use super::*;

#[tokio::test]
async fn handover_revokes_a_blocked_old_frame() {
    let epoch = ConnectionEpoch::new();
    let lease = epoch.lease(epoch.advance());
    let (started, wait) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        lease
            .while_current(async {
                started.send(()).unwrap();
                std::future::pending::<()>().await
            })
            .await
    });
    wait.await.unwrap();
    epoch.advance();
    assert_eq!(task.await.unwrap(), None);
}

#[test]
fn only_the_latest_epoch_is_current() {
    let epoch = ConnectionEpoch::new();
    assert!(!epoch.is_current(0));
    let first = epoch.advance();
    assert!(epoch.is_current(first));
    let second = epoch.advance();
    assert!(second > first);
    assert!(!epoch.is_current(first), "旧连接的帧要丢弃");
    assert!(epoch.is_current(second));
    let shared = epoch.clone();
    shared.advance();
    assert!(!epoch.is_current(second), "克隆共享同一计数");
}
