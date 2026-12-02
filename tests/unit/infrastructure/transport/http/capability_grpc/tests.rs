use super::*;

#[tokio::test]
async fn grpc_metadata_uses_the_connect_token_and_never_falls_back_to_access() {
    let context = Arc::new(HttpRequestContext::new());
    context
        .set_scoped_context(
            "example",
            "access-fixture".into(),
            "app".into(),
            "alice".into(),
            None,
        )
        .await;
    context
        .set_auth_context("connect-fixture".into(), None)
        .await;
    let transport = CapabilityGrpc::new("http://127.0.0.1:9".into(), context.clone());
    let mut request = tonic::Request::new(());
    transport
        .enrich_metadata(&mut request, transport.epoch().await, "alice", "app")
        .await
        .unwrap();
    assert_eq!(
        request.metadata().get("authorization").unwrap(),
        "Bearer connect-fixture"
    );

    context.set_auth_context(String::new(), None).await;
    let mut request = tonic::Request::new(());
    transport
        .enrich_metadata(&mut request, transport.epoch().await, "alice", "app")
        .await
        .unwrap();
    assert!(request.metadata().get("authorization").is_none());
}
