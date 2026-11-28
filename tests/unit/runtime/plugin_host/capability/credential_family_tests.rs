use super::*;
#[tokio::test]
async fn grpc_fallback_metadata_selects_connect_and_does_not_fall_back_to_access() {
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
    let api = CapabilityApi::new(
        "http://127.0.0.1:9",
        Arc::new(RwLock::new("alice".into())),
        "app",
        context.clone(),
    );
    let mut request = tonic::Request::new(());
    api.enrich_metadata(&mut request, context.core_epoch().await)
        .await
        .unwrap();
    assert_eq!(
        request
            .metadata()
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer connect-fixture"
    );
    context.set_auth_context(String::new(), None).await;
    let mut request = tonic::Request::new(());
    api.enrich_metadata(&mut request, context.core_epoch().await)
        .await
        .unwrap();
    assert!(request.metadata().get("authorization").is_none());
}
