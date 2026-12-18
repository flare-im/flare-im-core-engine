//! http-safety (contracts §6 H3–H9) for namespace service routes.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use super::*;
use crate::domain::config::port::{
    MultipartForm, ServiceCredentialOwner, ServiceCredentialSource, ServiceCredentials, ServiceHttp,
};
use crate::domain::config::{CoreEndpoints, RouteCredential, ServiceRoute};
use crate::infrastructure::transport::http::HttpRequestContext;
use crate::runtime::link::ConnectionRuntime;

/// A local origin answering each connection with `reply(head)`; heads are recorded lowercased.
#[cfg(not(target_arch = "wasm32"))]
async fn origin_server(
    reply: impl Fn(&str) -> String + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let heads = Arc::new(Mutex::new(Vec::new()));
    let seen = heads.clone();
    let reply = Arc::new(reply);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (seen, reply) = (seen.clone(), reply.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.windows(4).any(|part| part == b"\r\n\r\n") {
                    if stream.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                seen.lock().unwrap().push(head.clone());
                let _ = stream.write_all(reply(&head).as_bytes()).await;
            });
        }
    });
    (url, heads)
}

fn ok() -> String {
    "HTTP/1.1 200 OK\r\nSet-Cookie: s=1\r\nX-Echo: yes\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".into()
}

struct FixtureCredentials(Mutex<Option<ServiceCredentials>>);

#[async_trait::async_trait]
impl ServiceCredentialSource for FixtureCredentials {
    async fn current(&self) -> Option<ServiceCredentials> {
        self.0.lock().unwrap().clone()
    }
}

async fn service_http() -> (ServiceHttp, Arc<FixtureCredentials>) {
    let connection = Arc::new(ConnectionRuntime::new(
        Some(CoreEndpoints {
            base_url: "http://127.0.0.1:9".into(),
            websocket_url: "ws://127.0.0.1:9/ws".into(),
            quic_url: None,
            media_base_url: None,
            service_base_urls: BTreeMap::new(),
        }),
        true,
    ));
    let context = Arc::new(HttpRequestContext::new());
    let transport = HttpClient::with_context(String::new(), context);
    let source = Arc::new(FixtureCredentials(Mutex::new(Some(ServiceCredentials {
        owner: ServiceCredentialOwner {
            app_id: "app-a".into(),
            user_id: "alice".into(),
            generation: 1,
        },
        bearer: "session-fixture".into(),
        session_id: "session-a".into(),
    }))));
    (connection.service_http(&transport), source)
}

fn route(base: &str, credential: RouteCredential) -> ServiceRoute {
    ServiceRoute {
        base_url: Some(base.into()),
        credential,
        trust_session: credential == RouteCredential::Session,
        ..Default::default()
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn web_storage_binds_only_trusted_fixed_registrations_and_seals_their_addresses() {
    const BUSINESS_A: &str = "https://business-a.example/rest";
    const BUSINESS_B: &str = "https://business-b.example/rest";
    const OPTIONAL: &str = "https://optional.example/external";
    let initial = CoreEndpoints {
        base_url: "https://core.example/api".into(),
        websocket_url: "wss://core.example/ws".into(),
        quic_url: None,
        media_base_url: None,
        service_base_urls: BTreeMap::from([("line".into(), BUSINESS_A.into())]),
    };
    let transport = HttpClient::with_context(String::new(), Arc::new(HttpRequestContext::new()));
    let deployment = |fixed| {
        let connection = Arc::new(ConnectionRuntime::new(Some(initial.clone()), false));
        let http = connection.service_http(&transport);
        http.register_route("fixed", route(fixed, RouteCredential::Session), None)
            .unwrap();
        (connection, http)
    };
    let (running, http) = deployment(BUSINESS_A);
    http.register_route("maps", route(OPTIONAL, RouteCredential::None), None)
        .unwrap();
    http.register_route("plugin", route(OPTIONAL, RouteCredential::Delegated), None)
        .unwrap();
    http.register_route(
        "line",
        ServiceRoute {
            credential: RouteCredential::Session,
            trust_session: true,
            ..Default::default()
        },
        None,
    )
    .unwrap();

    let partition = running.web_storage_deployment().unwrap();
    let (restarted, _) = deployment(BUSINESS_A);
    let (other, _) = deployment(BUSINESS_B);
    assert_eq!(restarted.web_storage_deployment(), Some(partition));
    assert_ne!(other.web_storage_deployment(), Some(partition));

    for result in [
        http.register_route("fixed", route(BUSINESS_B, RouteCredential::Session), None),
        http.register_route("fixed", route(BUSINESS_A, RouteCredential::None), None),
        http.register_route(
            "additional",
            route(BUSINESS_B, RouteCredential::Session),
            None,
        ),
        http.unregister_route("fixed").map(|_| ()),
    ] {
        assert_eq!(
            result.unwrap_err().code(),
            Some(ErrorCode::ConfigurationError)
        );
    }
    assert_eq!(http.route_base("fixed").unwrap(), BUSINESS_A);
    assert!(http.session_allowed(BUSINESS_A));
    assert!(!http.session_allowed(BUSINESS_B));
    http.register_route("fixed", route(BUSINESS_A, RouteCredential::Session), None)
        .unwrap();
    http.register_route("maps", route(BUSINESS_B, RouteCredential::None), None)
        .unwrap();
    assert!(http.unregister_route("plugin").unwrap());

    let mut replacement = initial;
    replacement
        .service_base_urls
        .insert("line".into(), BUSINESS_B.into());
    replacement
        .service_base_urls
        .insert("fixed".into(), BUSINESS_B.into());
    assert!(running.replace_endpoints(replacement).unwrap().changed);
    assert_eq!(http.route_base("line").unwrap(), BUSINESS_B);
    assert_eq!(http.route_base("fixed").unwrap(), BUSINESS_A);
    assert_eq!(running.web_storage_deployment(), Some(partition));
}

fn get(target: ServiceTarget) -> ServiceRequest {
    ServiceRequest {
        target,
        method: "GET".into(),
        headers: BTreeMap::new(),
        body: None,
        credential: None,
        as_route: None,
        timeout_ms: Some(3_000),
    }
}

fn on_route(id: &str) -> ServiceTarget {
    ServiceTarget::Route {
        id: id.into(),
        path: "/probe".into(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn http_safety_session_token_only_to_trusted_origins() {
    let (trusted, trusted_heads) = origin_server(|_| ok()).await;
    let (other, other_heads) = origin_server(|_| ok()).await;
    let (http, source) = service_http().await;
    let lease = ServiceCredentialLease::capture(source).await.unwrap();
    http.register_route("ext.sso", route(&trusted, RouteCredential::Session), None)
        .unwrap();
    http.register_route("ext.maps", route(&other, RouteCredential::None), None)
        .unwrap();
    assert!(http.session_allowed(&format!("{trusted}/any")));
    assert!(!http.session_allowed(&format!("{other}/any")));

    let response = http
        .request_with_lease(get(on_route("ext.sso")), ServiceTransfer::default(), &lease)
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    assert!(trusted_heads.lock().unwrap()[0].contains("authorization: bearer session-fixture"));

    let mut claimed = get(ServiceTarget::Url(format!("{other}/probe")));
    claimed.credential = Some(RouteCredential::Session);
    let error = http.request(claimed).await.unwrap_err();
    assert_eq!(error.code(), Some(ErrorCode::PermissionDenied));
    let mut borrowed = get(ServiceTarget::Url(format!("{other}/probe")));
    borrowed.as_route = Some("ext.sso".into());
    assert_eq!(
        http.request(borrowed).await.unwrap_err().code(),
        Some(ErrorCode::PermissionDenied),
        "as a trusted route still judges the origin it is sent to"
    );
    assert!(other_heads.lock().unwrap().is_empty());
    assert!(
        ServiceRoute {
            trust_session: false,
            ..route(&other, RouteCredential::Session)
        }
        .validate("ext.app", true)
        .is_err(),
        "a session route without explicit trust is refused"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn http_safety_redirect_rejudges_credential() {
    let (sink, sink_heads) = origin_server(|_| ok()).await;
    let location = format!("{sink}/sink");
    let (trusted, _) = origin_server(move |_| {
        format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    })
    .await;
    let (http, source) = service_http().await;
    let lease = ServiceCredentialLease::capture(source).await.unwrap();
    let mut sso = route(&trusted, RouteCredential::Session);
    // The sink is a private address: only a route that allows it may be redirected there.
    sso.allow_private_network = true;
    http.register_route("ext.sso", sso, None).unwrap();
    let response = http
        .request_with_lease(get(on_route("ext.sso")), ServiceTransfer::default(), &lease)
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    let head = sink_heads.lock().unwrap()[0].clone();
    for forbidden in ["authorization:", "x-user-id:", "x-app-id:", "x-session-id:"] {
        assert!(!head.contains(forbidden), "redirect kept {forbidden}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn http_safety_typed_errors_no_fallback() {
    let (http, _) = service_http().await;
    assert_eq!(
        http.request(get(on_route("ext.missing")))
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::ConfigurationError),
        "an unknown route never falls back to the Core API"
    );
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    http.register_route("ext.down", route(&base, RouteCredential::None), None)
        .unwrap();
    assert_eq!(
        http.request(get(on_route("ext.down")))
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::NetworkUnreachable)
    );
    http.register_route("ext.acme", route(&base, RouteCredential::Delegated), None)
        .unwrap();
    assert_eq!(
        http.request(get(on_route("ext.acme")))
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::AuthenticationFailed)
    );
    assert!(http.unregister_route("ext.acme").unwrap());
    assert_eq!(
        http.request(get(on_route("ext.acme")))
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::ConfigurationError)
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn http_safety_interceptor_cannot_see_token() {
    struct Spy(Mutex<Vec<BTreeMap<String, String>>>);
    impl HttpInterceptor for Spy {
        fn on_request(
            &self,
            namespace: Option<&str>,
            request: &mut HttpRequestParts,
        ) -> Option<HttpResponseParts> {
            self.0.lock().unwrap().push(request.headers.clone());
            request
                .headers
                .insert("x-signature".into(), "signed".into());
            (namespace == Some("ext.short")).then(|| HttpResponseParts {
                status: 204,
                headers: BTreeMap::from([("set-cookie".into(), "s=1".into())]),
                body: Vec::new(),
            })
        }
    }
    let (trusted, heads) = origin_server(|_| ok()).await;
    let (http, source) = service_http().await;
    let lease = ServiceCredentialLease::capture(source).await.unwrap();
    http.register_route("ext.sso", route(&trusted, RouteCredential::Session), None)
        .unwrap();
    http.register_route("ext.short", route(&trusted, RouteCredential::None), None)
        .unwrap();
    let spy = Arc::new(Spy(Mutex::new(Vec::new())));
    http.add_interceptor("*", spy.clone()).unwrap();
    http.request_with_lease(get(on_route("ext.sso")), ServiceTransfer::default(), &lease)
        .await
        .unwrap();
    let seen = spy.0.lock().unwrap().clone();
    assert!(
        seen[0]
            .iter()
            .all(|(name, value)| !name.eq_ignore_ascii_case("authorization")
                && !value.contains("session-fixture"))
    );
    let head = heads.lock().unwrap()[0].clone();
    assert!(head.contains("x-signature: signed"));
    assert!(head.contains("authorization: bearer session-fixture"));

    let short = http.request(get(on_route("ext.short"))).await.unwrap();
    assert_eq!(short.status, 204);
    assert!(short.headers.is_empty(), "Set-Cookie is never handed out");
    assert_eq!(
        heads.lock().unwrap().len(),
        1,
        "a short-circuit sends nothing"
    );
    let generation = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let signal = crate::runtime::session::SessionEndSignal::new();
    assert!(
        http.bound_to("ext.sso", Arc::new(signal.watch(&generation, 1)))
            .add_interceptor("*", spy)
            .is_err(),
        "only host code registers interceptors"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn http_safety_full_url_defaults_to_no_credential() {
    let (target, heads) = origin_server(|_| ok()).await;
    let (http, _) = service_http().await;
    let mut request = get(ServiceTarget::Url(format!("{target}/open")));
    // The route only exists to let the request reach a loopback origin.
    http.register_route(
        "ext.local",
        ServiceRoute {
            allow_private_network: true,
            ..route(&target, RouteCredential::None)
        },
        None,
    )
    .unwrap();
    request.headers.insert("x-custom".into(), "1".into());
    let response = http.request(request).await.unwrap();
    assert_eq!(
        response.headers.get("x-echo").map(String::as_str),
        Some("yes")
    );
    assert!(!response.headers.contains_key("set-cookie"));
    let head = heads.lock().unwrap()[0].clone();
    assert!(head.contains("x-custom: 1"));
    for forbidden in ["authorization:", "x-user-id:", "x-app-id:", "x-session-id:"] {
        assert!(!head.contains(forbidden), "full URL carried {forbidden}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn http_safety_private_network_rejected_by_default() {
    let (http, _) = service_http().await;
    for url in [
        "http://127.0.0.1:9/x",
        "http://10.0.0.1/x",
        "http://169.254.169.254/latest",
        "http://localhost/x",
        "http://[::1]/x",
    ] {
        assert_eq!(
            http.request(get(ServiceTarget::Url(url.into())))
                .await
                .unwrap_err()
                .code(),
            Some(ErrorCode::PermissionDenied),
            "{url}"
        );
    }
    for url in [
        "file:///etc/passwd",
        "data:text/plain,x",
        "ftp://example.org/x",
    ] {
        assert_eq!(
            http.request(get(ServiceTarget::Url(url.into())))
                .await
                .unwrap_err()
                .code(),
            Some(ErrorCode::InvalidParameter),
            "{url}"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn http_safety_injected_headers_not_overridable() {
    let (trusted, heads) = origin_server(|_| ok()).await;
    let (http, source) = service_http().await;
    let lease = ServiceCredentialLease::capture(source).await.unwrap();
    let mut sso = route(&trusted, RouteCredential::Session);
    sso.headers.insert("x-route-default".into(), "route".into());
    http.register_route("ext.sso", sso, None).unwrap();
    let mut request = get(on_route("ext.sso"));
    request
        .headers
        .insert("Authorization".into(), "Bearer forged".into());
    request.headers.insert("X-User-Id".into(), "mallory".into());
    http.request_with_lease(request, ServiceTransfer::default(), &lease)
        .await
        .unwrap();
    let head = heads.lock().unwrap()[0].clone();
    assert!(head.contains("authorization: bearer session-fixture"));
    assert!(!head.contains("forged"));
    assert!(head.contains("x-user-id: alice"));
    assert!(!head.contains("mallory"));
    assert!(head.contains("x-route-default: route"));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_response_and_retry_cannot_cross_session_generations() {
    let (http, source) = service_http().await;
    let lease = ServiceCredentialLease::capture(source.clone())
        .await
        .unwrap();
    let authority = source.clone();
    let (base, heads) = origin_server(move |_| {
        let mut current = authority.0.lock().unwrap();
        let current = current.as_mut().unwrap();
        current.owner.generation += 1;
        current.bearer = "replacement-fixture".into();
        ok()
    })
    .await;
    http.register_route("ext.sso", route(&base, RouteCredential::Session), None)
        .unwrap();

    for _ in 0..2 {
        let error = http
            .request_with_lease(get(on_route("ext.sso")), ServiceTransfer::default(), &lease)
            .await
            .unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::NotConnected));
    }
    let seen = heads.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].contains("authorization: bearer session-fixture"));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn delegated_providers_get_the_request_owner_without_its_bearer() {
    #[derive(Default)]
    struct Delegated(Mutex<Option<ServiceCredentialOwner>>);

    #[async_trait::async_trait]
    impl RouteTokenProvider for Delegated {
        async fn token(
            &self,
            namespace: &str,
            _origin: &str,
            owner: Option<&ServiceCredentialOwner>,
        ) -> Result<String> {
            assert_eq!(namespace, "ext.delegated");
            *self.0.lock().unwrap() = owner.cloned();
            Ok("delegated-fixture".into())
        }
    }

    let (base, heads) = origin_server(|_| ok()).await;
    let (http, source) = service_http().await;
    let lease = ServiceCredentialLease::capture(source).await.unwrap();
    let provider = Arc::new(Delegated::default());
    http.register_route(
        "ext.delegated",
        route(&base, RouteCredential::Delegated),
        Some(provider.clone()),
    )
    .unwrap();
    http.request_with_lease(
        get(on_route("ext.delegated")),
        ServiceTransfer::default(),
        &lease,
    )
    .await
    .unwrap();

    assert!(provider.0.lock().unwrap().as_ref() == Some(lease.owner()));
    let seen = heads.lock().unwrap();
    assert!(seen[0].contains("authorization: bearer delegated-fixture"));
    assert!(!seen[0].contains("session-fixture"));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_download_cannot_commit_after_its_session_ends() {
    let (base, heads) = origin_server(|_| ok()).await;
    let (http, source) = service_http().await;
    let lease = ServiceCredentialLease::capture(source.clone())
        .await
        .unwrap();
    http.register_route("ext.files", route(&base, RouteCredential::Session), None)
        .unwrap();
    let root = std::env::temp_dir().join(format!(
        "flare-download-session-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    tokio::fs::create_dir(&root).await.unwrap();
    let dest = root.join("download.bin");
    let error = http
        .request_with_lease(
            get(on_route("ext.files")),
            ServiceTransfer {
                download_to: Some(dest.clone()),
                on_download: Some(Arc::new(move |_| {
                    source.0.lock().unwrap().take();
                })),
                ..Default::default()
            },
            &lease,
        )
        .await
        .unwrap_err();

    assert_eq!(error.code(), Some(ErrorCode::NotConnected));
    assert_eq!(heads.lock().unwrap().len(), 1);
    // The destination and its temporary sibling must both be absent.
    tokio::fs::remove_dir(&root).await.unwrap();
}

/// H7: a download lands in its file with progress up to the total; the multipart body
/// is cut with the boundary of the Content-Type that was sent.
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn transfers_stream_downloads_to_file_and_send_multipart() {
    let (base, heads) = origin_server(|_| ok()).await;
    let (http, _) = service_http().await;
    http.register_route("ext.files", route(&base, RouteCredential::None), None)
        .unwrap();
    let dest = std::env::temp_dir().join(format!("flare-h7-{}.bin", std::process::id()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let progress = seen.clone();
    let mut request = get(on_route("ext.files"));
    request.method = "POST".into();
    let response = http
        .request_with(
            request,
            ServiceTransfer {
                body: Some(ServiceBody::Multipart(MultipartForm::new().text("a", "b"))),
                download_to: Some(dest.clone()),
                on_download: Some(Arc::new(move |p| {
                    progress.lock().unwrap().push(p.downloaded)
                })),
                transfer_id: Some("h7".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(response.body.is_empty());
    assert_eq!(tokio::fs::read(&dest).await.unwrap(), b"ok");
    let _ = tokio::fs::remove_file(&dest).await; // best effort cleanup
    assert_eq!(seen.lock().unwrap().last(), Some(&2));
    let head = heads.lock().unwrap()[0].clone();
    assert!(head.contains("content-type: multipart/form-data; boundary=flare-"));
    assert!(
        !http.cancel_transfer("h7"),
        "a finished transfer is no longer cancellable"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn cancelling_one_of_two_file_transfers_preserves_the_completed_download() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let slow_base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let read = socket.read(&mut [0_u8; 4096]).await.unwrap();
        assert!(read > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\npartial")
            .await
            .unwrap();
        std::future::pending::<()>().await;
    });
    let (fast_base, _) = origin_server(|_| ok()).await;
    let (http, _) = service_http().await;
    http.register_route("ext.slow", route(&slow_base, RouteCredential::None), None)
        .unwrap();
    http.register_route("ext.fast", route(&fast_base, RouteCredential::None), None)
        .unwrap();
    let root = std::env::temp_dir().join(format!("flare-http-file-{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir(&root).await.unwrap();
    let destination = root.join("file.bin");
    let received = Arc::new(tokio::sync::Notify::new());
    let progress = received.clone();
    let pending = http.clone();
    let staged_destination = destination.clone();
    let slow = tokio::spawn(async move {
        pending
            .request_with(
                get(on_route("ext.slow")),
                ServiceTransfer {
                    download_to: Some(staged_destination),
                    transfer_id: Some("slow".into()),
                    on_download: Some(Arc::new(move |_| progress.notify_one())),
                    ..Default::default()
                },
            )
            .await
    });
    let budget = std::time::Duration::from_secs(2);
    tokio::time::timeout(budget, received.notified())
        .await
        .unwrap();
    assert!(!destination.exists());
    http.request_with(
        get(on_route("ext.fast")),
        ServiceTransfer {
            download_to: Some(destination.clone()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
    assert!(http.cancel_transfer("slow"));
    assert!(
        tokio::time::timeout(budget, slow)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    tokio::time::timeout(budget, async {
        while std::fs::read_dir(&root).unwrap().count() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(tokio::fs::read(&destination).await.unwrap(), b"ok");
    server.abort();
    tokio::fs::remove_dir_all(root).await.unwrap();
}
