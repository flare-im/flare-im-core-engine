use super::{CountingRenewal, HttpRequestContext, scripted_server};

#[tokio::test]
async fn retained_consume_uses_current_bearer_no_retry_and_validates_gateway_payload() {
    use crate::domain::message::model::MessageType;
    use crate::domain::message::port::MessageRetentionPort;
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context.set_auth_context("session".into(), None).await;
    context.ensure_identity("alice", "app").await;
    let renewal = std::sync::Arc::new(CountingRenewal(Default::default()));
    context.set_core_bearer_renewal(Some(renewal.clone())).await;
    let (url, server) = scripted_server(vec![
        (200, r#"{"code":0,"data":{"content":"SGk=","server_time_ms":1000,"state":{"lifecycle":"MESSAGE_RETENTION_LIFECYCLE_SCHEDULED","content_visibility":"CONTENT_VISIBILITY_AVAILABLE","first_triggered_at":1000,"expire_at":11000}}}"#),
        (200, r#"{"code":0,"data":{"server_time_ms":1001,"state":{"lifecycle":"MESSAGE_RETENTION_LIFECYCLE_EXPIRED","content_visibility":"CONTENT_VISIBILITY_PURGED"}}}"#),
        (200, r#"{"code":0,"data":{"content":"SGk=","server_time_ms":1002,"state":{"lifecycle":"UNKNOWN","content_visibility":"CONTENT_VISIBILITY_AVAILABLE"}}}"#),
        (401, r#"{"code":401,"reason":"TOKEN_EXPIRED","message":""}"#),
    ]).await;
    let http = super::super::HttpClient::with_context(url, context).with_core_bearer();
    assert!(http.consume("other", "room", "msg").await.is_err());
    let first = http
        .consume("alice", "room", "msg")
        .await
        .unwrap()
        .open(MessageType::Text, 0)
        .unwrap();
    assert_eq!(first.text.as_deref(), Some("Hi"));
    assert_eq!(first.remaining_ms, 10_000);
    let second = http
        .consume("alice", "room", "msg")
        .await
        .unwrap()
        .open(MessageType::Text, 0)
        .unwrap();
    assert!(second.expired && second.text.is_none());
    assert!(http.consume("alice", "room", "msg").await.is_err());
    assert!(http.consume("alice", "room", "msg").await.is_err());
    assert_eq!(server.await.unwrap(), vec!["Bearer session"; 4]);
    assert_eq!(renewal.0.load(std::sync::atomic::Ordering::SeqCst), 0);
}
