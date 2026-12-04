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
async fn capability_list_preserves_descriptors_and_uses_the_core_bearer() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(socket);
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("GET /api/v1/capabilities "));
        let mut authorization = None;
        loop {
            line.clear();
            stream.read_line(&mut line).await.unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("authorization")
            {
                authorization = Some(value.trim().to_owned());
            }
        }
        assert_eq!(authorization.as_deref(), Some("Bearer connect-fixture"));
        let response = serde_json::json!({"code": 0, "data": {"capabilities": [{
            "capability_id": "example.poll.read", "plugin_id": "example.poll", "version": "1.2.3",
            "scope": "app", "visibility": "public", "permissions": ["example.poll.read"],
            "message_types": ["poll"], "timeout_ms": 2500, "description": "Read a poll"
        }]}})
        .to_string();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            response.len()
        );
        let mut socket = stream.into_inner();
        socket.write_all(header.as_bytes()).await.unwrap();
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let context = scoped_context().await;
    let http = HttpClient::with_context(&endpoint, context.clone());
    let api = CapabilityApi::new(
        &endpoint,
        Arc::new(RwLock::new("alice".into())),
        "app",
        context,
    )
    .with_http_transport(http);
    let listed = tokio::time::timeout(std::time::Duration::from_secs(2), api.list_capabilities())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(listed).unwrap(),
        serde_json::json!([{
            "capabilityId": "example.poll.read", "pluginId": "example.poll", "version": "1.2.3",
            "scope": "app", "visibility": "public", "permissions": ["example.poll.read"],
            "messageTypes": ["poll"], "timeoutMs": 2500, "description": "Read a poll"
        }])
    );
    server.await.unwrap();
}
