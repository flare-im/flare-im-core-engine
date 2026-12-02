use super::*;

async fn scoped_context() -> Arc<HttpRequestContext> {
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
    context
}

#[tokio::test]
async fn capability_list_preserves_the_scoped_grpc_descriptors() {
    use flare_grpc_proto::capability::{capability_service_server::*, *};
    use tonic::{Request, Response, Status, transport::Server};

    struct Directory;

    #[tonic::async_trait]
    impl CapabilityService for Directory {
        async fn list_capabilities(
            &self,
            request: Request<ListCapabilitiesRequest>,
        ) -> std::result::Result<Response<ListCapabilitiesResponse>, Status> {
            assert_eq!(request.metadata().get("x-user-id").unwrap(), "alice");
            assert_eq!(request.metadata().get("x-tenant-id").unwrap(), "app");
            assert_eq!(
                request.metadata().get("authorization").unwrap(),
                "Bearer connect-fixture"
            );
            Ok(Response::new(ListCapabilitiesResponse {
                capabilities: vec![CapabilityDescriptor {
                    capability_id: "example.poll.read".into(),
                    plugin_id: "example.poll".into(),
                    version: "1.2.3".into(),
                    scope: "tenant".into(),
                    visibility: "public".into(),
                    permissions: vec!["example.poll.read".into()],
                    message_types: vec!["poll".into()],
                    timeout_ms: 2500,
                    description: "Read a poll".into(),
                }],
            }))
        }

        async fn dispatch(
            &self,
            _: Request<DispatchCapabilityRequest>,
        ) -> std::result::Result<Response<DispatchCapabilityResponse>, Status> {
            Err(Status::unimplemented("fixture only lists capabilities"))
        }

        async fn set_tenant_capability_switch(
            &self,
            _: Request<SetTenantCapabilitySwitchRequest>,
        ) -> std::result::Result<Response<SetTenantCapabilitySwitchResponse>, Status> {
            Err(Status::unimplemented("fixture only lists capabilities"))
        }

        async fn list_registered_plugins(
            &self,
            _: Request<ListRegisteredPluginsRequest>,
        ) -> std::result::Result<Response<ListRegisteredPluginsResponse>, Status> {
            Err(Status::unimplemented("fixture only lists capabilities"))
        }

        async fn administer(
            &self,
            _: Request<GenericRequest>,
        ) -> std::result::Result<Response<GenericResponse>, Status> {
            Err(Status::unimplemented("fixture only lists capabilities"))
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(
        Server::builder()
            .add_service(CapabilityServiceServer::new(Directory))
            .serve_with_incoming(tonic::transport::server::TcpIncoming::from(listener)),
    );
    let api = CapabilityApi::new(
        &endpoint,
        Arc::new(RwLock::new("alice".into())),
        "app",
        scoped_context().await,
    );
    let listed = tokio::time::timeout(std::time::Duration::from_secs(2), api.list_capabilities())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(listed).unwrap(),
        serde_json::json!([{
            "capabilityId": "example.poll.read", "pluginId": "example.poll", "version": "1.2.3",
            "scope": "tenant", "visibility": "public", "permissions": ["example.poll.read"],
            "messageTypes": ["poll"], "timeoutMs": 2500, "description": "Read a poll"
        }])
    );
    server.abort();
}
