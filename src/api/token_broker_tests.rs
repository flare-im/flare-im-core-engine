use super::*;
use std::sync::Mutex as StdMutex;

#[tokio::test]
async fn the_host_answer_resolves_the_waiting_renewal() {
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let seen_in_notify = Arc::clone(&seen);
    let broker = HostTokenBroker::new(move |id| seen_in_notify.lock().unwrap().push(id));
    let refresher = broker.refresher();

    let waiting = tokio::spawn(async move { refresher.refresh_connect_token().await });
    let request_id = loop {
        if let Some(id) = seen.lock().unwrap().first().copied() {
            break id;
        }
        tokio::task::yield_now().await;
    };
    assert!(broker.complete(request_id, Some("fresh".to_string())));
    assert_eq!(waiting.await.unwrap().as_deref(), Some("fresh"));
    // 同一请求号只能交回一次。
    assert!(!broker.complete(request_id, Some("again".to_string())));
}

#[tokio::test]
async fn an_abandoned_renewal_ignores_a_late_answer() {
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let seen_in_notify = Arc::clone(&seen);
    let broker = HostTokenBroker::new(move |id| seen_in_notify.lock().unwrap().push(id));
    let refresher = broker.refresher();

    let result = tokio::time::timeout(
        std::time::Duration::from_millis(20),
        refresher.refresh_connect_token(),
    )
    .await;
    assert!(result.is_err(), "nobody answered, the wait times out");
    let request_id = seen.lock().unwrap()[0];
    assert!(!broker.complete(request_id, Some("late".to_string())));
}

#[tokio::test]
async fn too_many_unanswered_renewals_fail_fast() {
    let broker = HostTokenBroker::new(|_| {});
    let mut held = Vec::new();
    for _ in 0..MAX_PENDING_RENEWALS {
        held.push(broker.begin().expect("room for a pending renewal"));
    }
    assert!(broker.begin().is_none());
    drop(held);
    assert!(broker.begin().is_some());
}
