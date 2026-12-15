use super::HttpRequestContext;

#[cfg(not(target_arch = "wasm32"))]
#[path = "retention.rs"]
mod retention;

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_clear_waiting_for_the_auth_lock_never_exposes_old_bearer_with_a_new_epoch() {
    use std::sync::Arc;
    let context = Arc::new(HttpRequestContext::new());
    context
        .set_auth_context("old-connect-fixture".into(), None)
        .await;
    context.ensure_identity("alice", "app-a").await;
    context
        .set_scoped_context(
            "example",
            "access-fixture".into(),
            "app-a".into(),
            "alice".into(),
            None,
        )
        .await;
    let held = context.core_auth.read().await;
    let c = context.clone();
    let (started, start) = tokio::sync::oneshot::channel();
    let clearing = tokio::spawn(async move {
        let _ = started.send(());
        c.set_auth_context(String::new(), None).await;
    });
    start.await.unwrap(); // single-thread test: the clear is queued on the write lock
    let (url, server) = authorization_of_one_request().await;
    let http = super::HttpClient::with_context(url, context.clone()).with_core_bearer();
    let request = tokio::spawn(async move { http.get::<serde_json::Value>("/", None).await });
    drop(held);
    clearing.await.unwrap();
    request.await.unwrap().unwrap();
    assert_eq!(server.await.unwrap(), None);
    // A scope captured without credentials cannot adopt the next login.
    let empty_epoch = context.core_epoch().await;
    context
        .set_auth_context("new-connect-fixture".into(), None)
        .await;
    context.ensure_identity("bob", "app-b").await;
    assert!(context.ensure_core_epoch(empty_epoch).await.is_err());
}

/// 起一个只收一次 PUT 的本地服务：返回请求头（小写）和请求体。
#[cfg(not(target_arch = "wasm32"))]
async fn one_shot_put_server() -> (
    String,
    tokio::task::JoinHandle<(std::collections::HashMap<String, String>, Vec<u8>)>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/bucket/object", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut headers = std::collections::HashMap::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((key, value)) = line.split_once(':') {
                headers.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
        let len: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).await.unwrap();
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nETag: \"abc\"\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        (headers, body)
    });
    (url, handle)
}

fn recorded_progress() -> (
    super::SentBytesCallback,
    std::sync::Arc<std::sync::Mutex<Vec<u64>>>,
) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    (
        std::sync::Arc::new(move |sent: u64| sink.lock().unwrap().push(sent)),
        seen,
    )
}

fn assert_progress_walks_to(seen: &[u64], total: u64) {
    assert!(seen.len() > 2, "应当逐块上报，实际只有 {seen:?}");
    assert!(
        seen.windows(2).all(|pair| pair[0] <= pair[1]),
        "进度不能倒退: {seen:?}"
    );
    assert_eq!(seen.last().copied(), Some(total));
    assert!(
        seen[..seen.len() - 1].iter().all(|sent| *sent < total),
        "响应成功前不能报满: {seen:?}"
    );
}

/// 带进度的 PUT 是流式 body：必须显式带 Content-Length（对象存储预签名 PUT
/// 拒收 chunked），字节不能错，进度逐块递增、成功后才报满。
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn put_bytes_with_progress_streams_with_content_length() {
    let (url, server) = one_shot_put_server().await;
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let (on_sent, seen) = recorded_progress();
    let mut headers = std::collections::HashMap::new();
    headers.insert("Content-Type".to_string(), "application/pdf".to_string());
    let response = super::HttpClient::new("http://unused")
        .put_bytes_full_url_with_progress(&url, &data, &headers, Some(on_sent))
        .await
        .expect("put");
    let (request_headers, body) = server.await.unwrap();
    assert_eq!(
        request_headers.get("content-length").map(String::as_str),
        Some("300000")
    );
    assert!(!request_headers.contains_key("transfer-encoding"));
    assert_eq!(
        request_headers.get("content-type").map(String::as_str),
        Some("application/pdf")
    );
    assert_eq!(body, data);
    assert_eq!(response.get("etag").map(String::as_str), Some("\"abc\""));
    assert_progress_walks_to(&seen.lock().unwrap(), 300_000);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn private_put_is_bounded_and_omits_request_identity() {
    let (url, server) = one_shot_put_server().await;
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context
        .set_auth_context("synthetic-im-token".into(), None)
        .await;
    context
        .set_scoped_context(
            "example",
            "synthetic-scoped-token".into(),
            "synthetic-app".into(),
            "synthetic-user".into(),
            None,
        )
        .await;
    let client = super::HttpClient::with_context("http://unused", context);
    client
        .put_private_bytes_full_url(
            &url,
            b"synthetic-private-bytes",
            "application/octet-stream",
            1024,
        )
        .await
        .unwrap();
    let (headers, body) = server.await.unwrap();
    assert_eq!(body, b"synthetic-private-bytes");
    for forbidden in ["authorization", "cookie", "x-user-id", "x-app-id"] {
        assert!(!headers.contains_key(forbidden));
    }
    let error = client
        .put_private_bytes_full_url(
            "http://127.0.0.1:1",
            b"too large",
            "application/octet-stream",
            1,
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        Some(crate::error::ErrorCode::InvalidParameter)
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn private_put_never_forwards_a_body_to_a_redirect_target() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let sink = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_url = format!("http://{}/must-not-receive", sink.local_addr().unwrap());
    let source = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let source_url = format!(
        "http://{}/private?synthetic_token=opaque",
        source.local_addr().unwrap()
    );
    let server = tokio::spawn(async move {
        let (mut socket, _) = source.accept().await.unwrap();
        let mut buffer = [0; 4096];
        let _ = socket.read(&mut buffer).await.unwrap();
        socket.write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {sink_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    });
    let client = super::HttpClient::new("http://unused");
    let error = client
        .put_private_bytes_full_url(
            &source_url,
            b"synthetic-private-bytes",
            "application/octet-stream",
            1024,
        )
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("synthetic_token"));
    server.await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), sink.accept())
            .await
            .is_err()
    );
    assert_eq!(client.private_clients.lock().unwrap().len(), 1);
}

#[cfg(not(target_arch = "wasm32"))]
async fn private_get_server(
    response: Vec<u8>,
) -> (
    String,
    tokio::task::JoinHandle<std::collections::HashMap<String, String>>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/private?synthetic_url_secret=opaque",
        listener.local_addr().unwrap()
    );
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut headers = std::collections::HashMap::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            if line.trim().is_empty() {
                break;
            }
            if let Some((key, value)) = line.split_once(':') {
                headers.insert(key.trim().to_ascii_lowercase(), value.trim().to_owned());
            }
        }
        reader.get_mut().write_all(&response).await.unwrap();
        headers
    });
    (url, server)
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn private_get_sends_only_explicit_capability_and_no_ambient_identity() {
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context
        .set_auth_context("synthetic-im-secret".into(), Some("en".into()))
        .await;
    context
        .set_scoped_context(
            "example",
            "synthetic-scoped-secret".into(),
            "synthetic-app".into(),
            "synthetic-user".into(),
            None,
        )
        .await;
    context.set_session_id("synthetic-session".into()).await;
    let client = super::HttpClient::with_context("http://unused", context);
    let explicit = std::collections::HashMap::from([(
        "x-object-capability".into(),
        "synthetic-object-grant".into(),
    )]);
    for _ in 0..2 {
        let (url, server) = private_get_server(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nSet-Cookie: ambient=synthetic-response-secret; Path=/\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc".to_vec()).await;
        let (bytes, content_type) = client
            .get_private_bytes_full_url(&url, &explicit, 3)
            .await
            .unwrap();
        assert_eq!(bytes, b"abc");
        assert_eq!(content_type, "image/png");
        let headers = server.await.unwrap();
        assert_eq!(headers["x-object-capability"], "synthetic-object-grant");
        assert_eq!(headers["cache-control"], "no-store");
        for forbidden in [
            "authorization",
            "cookie",
            "referer",
            "origin",
            "accept-language",
            "x-user-id",
            "x-app-id",
            "x-session-id",
            "x-trace-id",
            "x-request-id",
        ] {
            assert!(
                !headers.contains_key(forbidden),
                "unexpected ambient header {forbidden}"
            );
        }
    }
    let denied = std::collections::HashMap::from([(
        "Authorization".into(),
        "Bearer synthetic-explicit-secret".into(),
    )]);
    let error = client
        .get_private_bytes_full_url(
            "http://127.0.0.1:1/private?synthetic_url_secret=opaque",
            &denied,
            3,
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        Some(crate::error::ErrorCode::InvalidParameter)
    );
    assert!(!format!("{error:?}").contains("synthetic"));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn private_get_does_not_follow_redirects_or_expose_error_bodies() {
    let sink = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{}/sink?synthetic_redirect_secret=opaque\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        sink.local_addr().unwrap()
    );
    let (url, server) = private_get_server(redirect.into_bytes()).await;
    let client = super::HttpClient::new("http://unused");
    let explicit = std::collections::HashMap::from([(
        "x-object-capability".into(),
        "synthetic-header-secret".into(),
    )]);
    let error = client
        .get_private_bytes_full_url(&url, &explicit, 1024)
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        Some(crate::error::ErrorCode::ServiceUnavailable)
    );
    assert!(!format!("{error:?}").contains("synthetic"));
    server.await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), sink.accept())
            .await
            .is_err()
    );
    let body = "synthetic-response-secret";
    let (url, server) = private_get_server(format!("HTTP/1.1 403 Forbidden\r\nX-Private: synthetic-header-secret\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()).await;
    let error = client
        .get_private_bytes_full_url(&url, &explicit, 1)
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        Some(crate::error::ErrorCode::PermissionDenied)
    );
    assert!(!format!("{error:?}").contains("synthetic"));
    server.await.unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn private_get_rejects_declared_and_streamed_oversize_bodies() {
    let client = super::HttpClient::new("http://unused");
    for response in [
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 9999\r\nConnection: close\r\n\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n3\r\ndef\r\n0\r\n\r\n".to_vec(),
        ] {
            let (url, server) = private_get_server(response).await;
            let error = client.get_private_bytes_full_url(&url, &std::collections::HashMap::new(), 4).await.unwrap_err();
            assert_eq!(error.code(), Some(crate::error::ErrorCode::ResourceExhausted));
            assert!(!format!("{error:?}").contains("synthetic"));
            server.await.unwrap();
        }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn private_get_timeout_includes_the_body_and_has_no_url_diagnostic() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let source = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/private?synthetic_url_secret=opaque",
        source.local_addr().unwrap()
    );
    let server = tokio::spawn(async move {
        let (socket, _) = source.accept().await.unwrap();
        let mut socket = BufReader::new(socket);
        loop {
            let mut line = String::new();
            assert!(socket.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
        }
        socket
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 8\r\n\r\na")
            .await
            .unwrap();
        futures::future::pending::<()>().await;
    });
    let client = super::HttpClient::new("http://unused");
    client.private_clients.lock().unwrap().insert(
        Vec::new(),
        Ok(reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_millis(100))
            .build()
            .unwrap()),
    );
    let error = client
        .get_private_bytes_full_url(&url, &std::collections::HashMap::new(), 8)
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        Some(crate::error::ErrorCode::OperationTimeout)
    );
    assert!(!format!("{error:?}").contains("synthetic"));
    server.abort();
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn put_file_with_progress_streams_the_whole_file() {
    let (url, server) = one_shot_put_server().await;
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 13) as u8).collect();
    let path = std::env::temp_dir().join(format!("flare-put-progress-{}.bin", std::process::id()));
    std::fs::write(&path, &data).unwrap();
    let (on_sent, seen) = recorded_progress();
    super::HttpClient::new("http://unused")
        .put_file_full_url_with_progress(
            &url,
            &path,
            data.len() as u64,
            &std::collections::HashMap::new(),
            Some(on_sent),
        )
        .await
        .expect("put");
    let (request_headers, body) = server.await.unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(
        request_headers.get("content-length").map(String::as_str),
        Some("200000")
    );
    assert_eq!(body, data);
    assert_progress_walks_to(&seen.lock().unwrap(), 200_000);
}

#[tokio::test]
async fn clearing_scoped_context_never_falls_back_to_im_auth() {
    let context = HttpRequestContext::new();
    context.set_auth_context("im-token".to_string(), None).await;
    context
        .set_scoped_context(
            "example",
            "old-scoped-token".to_string(),
            "app-a".to_string(),
            "alice".to_string(),
            None,
        )
        .await;
    context.set_session_id("session-a".to_string()).await;

    let headers = context.build_scoped_headers(Some("example")).await;
    assert_eq!(
        headers.get("Authorization").map(String::as_str),
        Some("Bearer old-scoped-token")
    );
    assert_eq!(headers.get("x-app-id").map(String::as_str), Some("app-a"));
    assert_eq!(headers.get("x-user-id").map(String::as_str), Some("alice"));
    assert_eq!(
        headers.get("x-session-id").map(String::as_str),
        Some("session-a")
    );

    context.ensure_identity("alice", "app-a").await;
    // Core HTTP never receives a scoped bearer.
    let core = context.build_core_headers().await;
    assert_eq!(
        core.get("Authorization").map(String::as_str),
        Some("Bearer im-token")
    );
    assert_eq!(core.get("x-app-id").map(String::as_str), Some("app-a"));

    context.clear_scoped_context().await;

    let headers = context.build_scoped_headers(Some("example")).await;
    assert!(!headers.contains_key("Authorization"));
    assert_eq!(
        context
            .build_core_headers()
            .await
            .get("Authorization")
            .map(String::as_str),
        Some("Bearer im-token")
    );
    assert_eq!(headers.get("x-app-id").map(String::as_str), Some("0"));
    assert_eq!(headers.get("x-user-id"), None);
    assert_eq!(headers.get("x-session-id"), None);
}

/// Serves one request, answers `{}` and returns its Authorization header.
#[cfg(not(target_arch = "wasm32"))]
async fn authorization_of_one_request() -> (String, tokio::task::JoinHandle<Option<String>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        let mut buf = [0u8; 1024];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = socket.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            head.extend_from_slice(&buf[..n]);
        }
        socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}")
                .await
                .unwrap();
        String::from_utf8_lossy(&head).lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_string())
        })
    });
    (url, server)
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn core_clients_send_the_im_token_beside_a_scoped_session() {
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context.set_auth_context("im-token".into(), None).await;
    context
        .set_scoped_context(
            "example",
            "scoped-token".into(),
            "app-a".into(),
            "alice".into(),
            None,
        )
        .await;
    for (core, expected) in [(true, "Bearer im-token"), (false, "Bearer scoped-token")] {
        let (url, server) = authorization_of_one_request().await;
        let client = super::HttpClient::with_context(url, std::sync::Arc::clone(&context));
        let client = if core {
            client.with_core_bearer()
        } else {
            client.with_credential_scope("example")
        };
        let _: serde_json::Value = client.get("/x", None).await.expect("request");
        assert_eq!(server.await.unwrap().as_deref(), Some(expected));
    }
}

/// Answers each request in order with the given status/body and records its Authorization.
#[cfg(not(target_arch = "wasm32"))]
async fn scripted_server(
    replies: Vec<(u16, &'static str)>,
) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut seen = Vec::new();
        for (status, body) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut buf = [0u8; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                head.extend_from_slice(&buf[..n]);
            }
            seen.push(
                String::from_utf8_lossy(&head)
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("authorization")
                            .then(|| value.trim().to_string())
                    })
                    .unwrap_or_default(),
            );
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
        seen
    });
    (url, server)
}

struct CountingRenewal(std::sync::atomic::AtomicUsize);

#[async_trait::async_trait]
impl super::CoreBearerRenewal for CountingRenewal {
    async fn renew(&self) -> Option<String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some("fresh-token".into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn an_expired_core_bearer_is_renewed_once_and_the_request_retried() {
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context.set_auth_context("expired-token".into(), None).await;
    let renewal = std::sync::Arc::new(CountingRenewal(Default::default()));
    context
        .set_core_bearer_renewal(Some(
            renewal.clone() as std::sync::Arc<dyn super::CoreBearerRenewal>
        ))
        .await;
    let (url, server) = scripted_server(vec![
        (401, r#"{"code":401,"reason":"TOKEN_EXPIRED","message":""}"#),
        (200, "{}"),
    ])
    .await;
    let client =
        super::HttpClient::with_context(url, std::sync::Arc::clone(&context)).with_core_bearer();
    let _: serde_json::Value = client
        .post("/x", &serde_json::json!({}))
        .await
        .expect("retried");
    assert_eq!(
        server.await.unwrap(),
        vec![
            "Bearer expired-token".to_string(),
            "Bearer fresh-token".to_string()
        ]
    );
    assert_eq!(renewal.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    // The renewed bearer stays for later Core requests.
    assert_eq!(
        context
            .build_core_headers()
            .await
            .get("Authorization")
            .map(String::as_str),
        Some("Bearer fresh-token")
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn other_rejections_and_scoped_clients_are_not_renewed() {
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context.set_auth_context("im-token".into(), None).await;
    let renewal = std::sync::Arc::new(CountingRenewal(Default::default()));
    context
        .set_core_bearer_renewal(Some(
            renewal.clone() as std::sync::Arc<dyn super::CoreBearerRenewal>
        ))
        .await;
    // A revoked (not expired) bearer is final.
    let (url, server) = scripted_server(vec![(401, r#"{"error":"TOKEN_REVOKED"}"#)]).await;
    let client =
        super::HttpClient::with_context(url, std::sync::Arc::clone(&context)).with_core_bearer();
    assert!(
        client
            .post::<_, serde_json::Value>("/x", &serde_json::json!({}))
            .await
            .is_err()
    );
    assert_eq!(server.await.unwrap().len(), 1);
    // Scoped clients carry their own session and never renew the Core bearer.
    let (url, server) = scripted_server(vec![(
        401,
        r#"{"code":401,"reason":"TOKEN_EXPIRED","message":""}"#,
    )])
    .await;
    let client = super::HttpClient::with_context(url, std::sync::Arc::clone(&context));
    assert!(
        client
            .post::<_, serde_json::Value>("/x", &serde_json::json!({}))
            .await
            .is_err()
    );
    assert_eq!(server.await.unwrap().len(), 1);
    assert_eq!(renewal.0.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn one_use_requests_never_retry_or_renew_after_a_real_http_failure() {
    for (status, body) in [
        (503, r#"{"reason":"OVERLOADED"}"#),
        (401, r#"{"code":401,"reason":"TOKEN_EXPIRED","message":""}"#),
    ] {
        let context = std::sync::Arc::new(HttpRequestContext::new());
        context.set_auth_context("expired-token".into(), None).await;
        let renewal = std::sync::Arc::new(CountingRenewal(Default::default()));
        context.set_core_bearer_renewal(Some(renewal.clone())).await;
        let (url, server) = scripted_server(vec![(status, body)]).await;
        let original = super::HttpClient::with_context(url, context).with_core_bearer();
        let once = original.without_retries();
        let error = once
            .post_idempotent::<_, serde_json::Value>(
                "/one-use",
                &serde_json::json!({"proof":"memory-only"}),
                "test-key",
            )
            .await
            .expect_err("one response is final");
        assert_eq!(server.await.unwrap(), vec!["Bearer expired-token"]);
        assert_eq!(renewal.0.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(
            error
                .as_localized()
                .and_then(|e| e.params)
                .and_then(|p| p.get("httpStatus").cloned()),
            Some(status.to_string())
        );
        assert!(
            original.retry_enabled,
            "clone policy must not alter ordinary callers"
        );
    }
}

#[tokio::test]
async fn concurrent_core_expiries_share_one_renewal() {
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context.set_auth_context("expired-token".into(), None).await;
    let renewal = std::sync::Arc::new(CountingRenewal(Default::default()));
    context.set_core_bearer_renewal(Some(renewal.clone())).await;
    let calls = (0..16).map(|_| context.renew_core_bearer("expired-token"));
    assert!(
        futures::future::join_all(calls)
            .await
            .iter()
            .all(|token| token.as_deref() == Some("fresh-token"))
    );
    assert_eq!(renewal.0.load(std::sync::atomic::Ordering::SeqCst), 1);
}

struct HeldRenewal {
    started: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl super::CoreBearerRenewal for HeldRenewal {
    async fn renew(&self) -> Option<String> {
        self.started.notify_one();
        self.release.notified().await;
        Some("late-old-session-token".into())
    }
}

#[tokio::test]
async fn a_renewal_finishing_after_logout_cannot_revive_the_bearer() {
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context.set_auth_context("expired-token".into(), None).await;
    let renewal = std::sync::Arc::new(HeldRenewal {
        started: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
    });
    context.set_core_bearer_renewal(Some(renewal.clone())).await;
    let c = context.clone();
    let task = tokio::spawn(async move { c.renew_core_bearer("expired-token").await });
    renewal.started.notified().await;
    context.set_auth_context(String::new(), None).await;
    context
        .set_auth_context("new-login-token".into(), None)
        .await;
    renewal.release.notify_one();
    assert_eq!(task.await.unwrap(), None);
    assert_eq!(
        context.build_core_headers().await["Authorization"],
        "Bearer new-login-token"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_second_expiry_is_final_and_message_text_cannot_trigger_refresh() {
    let context = std::sync::Arc::new(HttpRequestContext::new());
    context.set_auth_context("expired-token".into(), None).await;
    let renewal = std::sync::Arc::new(CountingRenewal(Default::default()));
    context.set_core_bearer_renewal(Some(renewal.clone())).await;
    let expired = r#"{"code":401,"reason":"TOKEN_EXPIRED","message":""}"#;
    let (url, server) = scripted_server(vec![(401, expired), (401, expired)]).await;
    let client = super::HttpClient::with_context(url, context.clone()).with_core_bearer();
    assert!(client.get::<serde_json::Value>("/x", None).await.is_err());
    assert_eq!(server.await.unwrap().len(), 2);
    assert_eq!(renewal.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    let (url, server) = scripted_server(vec![(
        401,
        r#"{"code":401,"reason":"TOKEN_REVOKED","message":"TOKEN_EXPIRED"}"#,
    )])
    .await;
    let client = super::HttpClient::with_context(url, context).with_core_bearer();
    assert!(client.get::<serde_json::Value>("/x", None).await.is_err());
    assert_eq!(server.await.unwrap().len(), 1);
    assert_eq!(renewal.0.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_private_ca_client_loads_the_ca_and_reports_an_unreadable_one() {
    use flare_im_transport::TlsConfig;
    let cert = rcgen::generate_simple_self_signed(vec!["im.example.test".to_string()]).unwrap();
    let path = std::env::temp_dir().join(format!("flare-http-ca-{}.pem", uuid::Uuid::new_v4()));
    std::fs::write(&path, cert.cert.pem()).unwrap();
    let trusted = super::HttpClient::with_tls(
        "https://im.example.test",
        TlsConfig::none().with_ca_cert(path.clone()),
    );
    std::fs::remove_file(&path).unwrap();
    assert!(trusted.tls_config_error.is_none());
    assert!(trusted.context.is_none());

    let missing = super::HttpClient::with_tls(
        "https://im.example.test",
        TlsConfig::none().with_ca_cert(path),
    );
    assert!(missing.tls_config_error.is_some());
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_request_that_never_left_is_marked_network_unreachable() {
    // 1 号端口没人监听：连接被拒，请求没发出去。
    let client = super::HttpClient::new("http://127.0.0.1:1");
    let error = client
        .post::<_, serde_json::Value>("/api/v1/auth/refresh", &serde_json::json!({}))
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        Some(crate::error::ErrorCode::NetworkUnreachable),
        "{error}"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_request_cut_off_after_connecting_is_not_claimed_unsent() {
    // 连上后对方一字不回就断开：请求可能已被处理，不能说它没发出去。
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            drop(socket);
        }
    });
    let client = super::HttpClient::new(format!("http://{addr}"));
    let error = client
        .post::<_, serde_json::Value>("/api/v1/auth/refresh", &serde_json::json!({}))
        .await
        .unwrap_err();
    assert_ne!(
        error.code(),
        Some(crate::error::ErrorCode::NetworkUnreachable),
        "{error}"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn access_point_pins_get_their_own_client_and_never_fall_back() {
    use super::HttpClient;
    use flare_im_transport::TlsConfig;

    let http = HttpClient::with_tls("https://ap.example", TlsConfig::none());
    http.client_for(&[]).expect("no pins: the CA-only client");
    assert!(http.pinned_clients.lock().unwrap().is_empty());

    let pin = format!("spki-sha256/{}", "ab".repeat(32));
    http.client_for(std::slice::from_ref(&pin))
        .expect("a valid pin");
    http.clone()
        .client_for(std::slice::from_ref(&pin))
        .expect("the same pin from a clone");
    assert_eq!(http.pinned_clients.lock().unwrap().len(), 1);

    let error = http
        .client_for(&["not-a-pin".to_string()])
        .expect_err("an invalid pin must not fall back to an unpinned client");
    assert_eq!(
        error.code(),
        Some(crate::error::ErrorCode::ConfigurationError)
    );
}

impl HttpRequestContext {
    pub(crate) async fn renew_core_bearer(&self, rejected: &str) -> Option<String> {
        self.renew_core_bearer_for_epoch(rejected, self.core_epoch().await)
            .await
    }
}
