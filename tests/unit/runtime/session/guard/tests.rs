use super::*;
use tokio::sync::Notify;
use tokio::time::timeout;

#[tokio::test]
async fn run_aborts_when_session_changes_before_operation_completes() {
    let current_user_id = Arc::new(RwLock::new("alice".to_string()));
    let guard = SessionGuard::new(current_user_id.clone(), "test");
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let op_started = started.clone();
    let op_release = release.clone();
    let operation = async move {
        op_started.notify_one();
        op_release.notified().await;
        Ok::<_, CoreSdkError>("stale")
    };

    let task = tokio::spawn(async move { guard.run(operation).await });
    started.notified().await;
    *current_user_id.write().await = String::new();

    let err = timeout(Duration::from_secs(1), task)
        .await
        .expect("session change should abort guard")
        .expect("guard task should not panic")
        .expect_err("session change must fail the operation");
    assert_eq!(err.code(), Some(ErrorCode::NotConnected));
}
