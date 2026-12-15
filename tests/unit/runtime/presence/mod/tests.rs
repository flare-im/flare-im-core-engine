use super::*;

#[test]
fn offline_presence_defaults_to_offline_status() {
    let dto = PresenceEngine::offline("alice");
    assert_eq!(dto.user_id, "alice");
    assert!(!dto.is_online);
    assert_eq!(dto.status, "offline");
    assert!(dto.devices.is_empty());
}

#[test]
fn user_presence_dto_deserializes_gateway_http_payload() {
    let json = r#"{
            "user_id": "alice",
            "is_online": true,
            "status": "online",
            "last_seen":"1970-01-01T00:00:00.042Z",
            "devices": [{
                "device_id": "d1",
                "platform": "web",
                "model": "Mac",
                "os_version": "14",
                "last_active_time":"1970-01-01T00:00:00.099Z",
                "priority": "DEVICE_PRIORITY_NORMAL",
                "token_version": "7",
                "connection_quality": {
                    "rtt_ms": 12,
                    "packet_loss_rate": 0.25,
                    "last_measured_at": 42,
                    "network_type": "wifi",
                    "signal_strength": 4
                },
                "conversation_id": "c1",
                "gateway_id": "gw1",
                "server_id": "srv1"
            }]
        }"#;
    let wire: HttpUserPresence =
        serde_json::from_str(json).expect("deserialize presence wire model");
    let dto: UserPresenceDto = wire.into();
    assert_eq!(dto.user_id, "alice");
    assert!(dto.is_online);
    assert_eq!(dto.devices[0].conversation_id, "c1");
    assert_eq!(
        dto.devices[0]
            .connection_quality
            .as_ref()
            .map(|q| q.network_type.as_str()),
        Some("wifi")
    );
}

fn device(device_id: &str, conversation_id: &str, last_active_time_ms: i64) -> DevicePresenceDto {
    DevicePresenceDto {
        device_id: device_id.to_string(),
        platform: "web".to_string(),
        model: "Browser".to_string(),
        os_version: "macOS".to_string(),
        last_active_time_ms,
        priority: 2,
        token_version: 1,
        connection_quality: None,
        conversation_id: conversation_id.to_string(),
        gateway_id: "gateway".to_string(),
        server_id: "server".to_string(),
    }
}

#[test]
fn current_device_presence_selects_exact_device_id_not_recent_device() {
    let selected = current_device_presence(
        vec![
            device("device-b", "conn-b", 300),
            device("device-a", "conn-a", 100),
        ],
        "device-a",
    )
    .expect("current device");

    assert_eq!(selected.device_id, "device-a");
    assert_eq!(selected.conversation_id, "conn-a");
}

/// 本机桩：依次接受 `responses.len()` 个连接，每个连接读一个请求并回对应的响应；
/// 返回每个请求的「方法 路径」行与请求体。
#[cfg(not(target_arch = "wasm32"))]
async fn gateway_stub(
    responses: Vec<(u16, &'static str)>,
) -> (String, tokio::task::JoinHandle<Vec<(String, String)>>) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        let mut seen = Vec::new();
        for (status, body) in responses {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).await.unwrap();
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                if let Some((key, value)) = line.split_once(':')
                    && key.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap();
                }
            }
            let mut request_body = vec![0u8; content_length];
            reader.read_exact(&mut request_body).await.unwrap();
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
            let line = request_line.trim_end();
            let line = line.strip_suffix(" HTTP/1.1").unwrap_or(line).to_string();
            seen.push((line, String::from_utf8(request_body).unwrap()));
        }
        seen
    });
    (base, handle)
}

#[cfg(not(target_arch = "wasm32"))]
fn presence_api(base: &str, user_id: &str, device_id: &str) -> PresenceEngine {
    PresenceEngine::new(
        HttpClient::new(base),
        Arc::new(RwLock::new(user_id.to_string())),
        device_id,
        EventBus::new(),
    )
}

/// 在线状态查询里的当前设备（登出按它的 conversationId 走）。
#[cfg(not(target_arch = "wasm32"))]
const PRESENCE_WITH_CURRENT_DEVICE: &str = r#"{"code":0,"data":{
        "user_id":"alice","is_online":true,"status":"online","last_seen":"1970-01-01T00:00:00.001Z",
        "devices":[{"device_id":"dev-a","platform":"pc","model":"m","os_version":"1",
            "last_active_time":"1970-01-01T00:00:00.001Z","priority":"DEVICE_PRIORITY_HIGH","token_version":"1","connection_quality":null,
            "conversation_id":"conn-a","gateway_id":"gw","server_id":"srv"}]}}"#;

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn reading_presence_returns_locally_then_revalidates_and_notifies() {
    const PRESENCE_BATCH: &str = r#"{"code":0,"data":{"presences":{"alice":{
        "user_id":"alice","is_online":true,"status":"online","last_seen":"1970-01-01T00:00:00.001Z",
        "devices":[{"device_id":"dev-a","platform":"pc","model":"m","os_version":"1",
            "last_active_time":"1970-01-01T00:00:00.001Z","priority":"DEVICE_PRIORITY_HIGH","token_version":"1","connection_quality":null,
            "conversation_id":"conn-a","gateway_id":"gw","server_id":"srv"}]}}}}"#;
    let (base, gateway) = gateway_stub(vec![(200, PRESENCE_BATCH)]).await;
    let bus = EventBus::new();
    let mut changes =
        bus.subscribe_filter(SdkEventType::Message(MessageEventType::PresenceChanged));
    let api = PresenceEngine::new(
        HttpClient::new(&base),
        Arc::new(RwLock::new("viewer".to_owned())),
        "local-device",
        bus,
    );
    let cold = api.get_user_presence(" alice ").await.unwrap();
    assert_eq!(cold.user_id, "alice");
    assert!(!cold.freshness.first_sync_complete);
    assert!(matches!(
        tokio::time::timeout(std::time::Duration::from_secs(2), changes.recv()).await,
        Ok(Ok(SdkEvent::Message(MessageEvent::PresenceChanged {
            origin: PresenceChangeOrigin::Snapshot {
                online: true,
                known: true
            },
            ..
        })))
    ));
    let fetched = api.get_user_presence("alice").await.unwrap();
    assert!(fetched.freshness.first_sync_complete);
    assert!(fetched.freshness.local_version.is_some());
    assert!(fetched.freshness.last_synced_at.is_some());
    assert_eq!(fetched.user_id, "alice");
    assert!(fetched.is_online);
    assert_eq!(fetched.status, "online");
    assert_eq!(fetched.devices[0].device_id, "dev-a");
    let after = api.get_user_presence("alice").await.unwrap();
    assert_eq!(
        serde_json::to_value(after).unwrap(),
        serde_json::to_value(fetched).unwrap()
    );
    assert_eq!(
        api.get_user_presence(" ").await.unwrap_err().code(),
        Some(ErrorCode::InvalidParameter)
    );
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), gateway)
            .await
            .unwrap()
            .unwrap(),
        vec![(
            "POST /api/v1/presence/users/batch".into(),
            r#"{"user_ids":["alice"]}"#.into()
        )]
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn presence_paths_encode_opaque_ids_as_one_segment() {
    const DEVICES: &str = r#"{"code":0,"data":{"devices":[]}}"#;
    const DEVICE: &str = r#"{"code":0,"data":{"device_id":"device","platform":"pc","model":"m",
        "os_version":"1","last_active_time":"1970-01-01T00:00:00.001Z","priority":"DEVICE_PRIORITY_HIGH","token_version":"1",
        "conversation_id":"conn-a","gateway_id":"gw","server_id":"srv"}}"#;
    const KICKED: &str = r#"{"code":0,"data":{"success":true}}"#;
    let (base, gateway) = gateway_stub(vec![
        (200, PRESENCE_WITH_CURRENT_DEVICE),
        (200, DEVICES),
        (200, DEVICE),
        (200, KICKED),
    ])
    .await;
    let api = presence_api(&base, "user/甲?%", "local-device");
    api.logout_user_device_presence(" user/甲?% ")
        .await
        .unwrap();
    assert!(api.list_current_user_devices().await.unwrap().is_empty());
    assert_eq!(
        api.get_device(" dev#?/%2F ").await.unwrap().device_id,
        "device"
    );
    assert!(api.kick_device("dev#?/%2F", " remote ").await.unwrap());
    assert_eq!(
        api.get_device("..").await.unwrap_err().code(),
        Some(ErrorCode::InvalidParameter)
    );
    assert_eq!(
        api.get_user_presence(".").await.unwrap_err().code(),
        Some(ErrorCode::InvalidParameter)
    );

    let seen = gateway.await.unwrap();
    let paths: Vec<_> = seen.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "GET /api/v1/presence/users/user%2F%E7%94%B2%3F%25",
            "GET /api/v1/presence/users/user%2F%E7%94%B2%3F%25/devices",
            "GET /api/v1/presence/devices/dev%23%3F%2F%252F",
            "POST /api/v1/presence/devices/dev%23%3F%2F%252F/kick",
        ],
    );
    assert_eq!(seen[3].1, r#"{"reason":"remote"}"#);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn retired_presence_handle_rejects_device_operations_after_same_user_relogin() {
    use crate::runtime::session::SessionEndSignal;
    use std::sync::atomic::{AtomicU64, Ordering};

    let api = presence_api("http://127.0.0.1:1", "alice", "dev-a");
    let signal = SessionEndSignal::new();
    let generation = Arc::new(AtomicU64::new(1));
    let old = api.clone().for_session(signal.watch(&generation, 1));
    old.subscribe_user_presence(Vec::new()).await.unwrap();

    generation.store(2, Ordering::Release);
    signal.notify();
    for err in [
        old.list_current_user_devices().await.unwrap_err(),
        old.get_device("dev-a").await.unwrap_err(),
        old.kick_device("dev-a", "manual").await.unwrap_err(),
        old.logout_current_device_presence().await.unwrap_err(),
        old.subscribe_user_presence(Vec::new()).await.unwrap_err(),
    ] {
        assert_eq!(err.code(), Some(ErrorCode::NotConnected));
    }
    api.for_session(signal.watch(&generation, 2))
        .subscribe_user_presence(Vec::new())
        .await
        .unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn subscription_delivers_snapshots_and_reuses_its_cursor() {
    const INITIAL: &str = r#"{"code":0,"data":{"cursor":"initial","presences":{
        "peer":{"user_id":"peer","status":"online","is_online":true,"last_seen":"1970-01-01T00:00:00.001Z","devices":[]}}}}"#;
    const UPDATED: &str = r#"{"code":0,"data":{"cursor":"updated","presences":{
        "peer":{"user_id":"peer","status":"offline","is_online":false,"last_seen":"1970-01-01T00:00:00.002Z","devices":[]}}}}"#;
    let (base, gateway) = gateway_stub(vec![(200, INITIAL), (200, UPDATED)]).await;
    let bus = EventBus::new();
    let mut changes =
        bus.subscribe_filter(SdkEventType::Message(MessageEventType::PresenceChanged));
    let api = PresenceEngine::new(
        HttpClient::new(&base),
        Arc::new(RwLock::new("viewer".into())),
        "local-device",
        bus,
    );

    api.subscribe_user_presence(vec![" peer ".into(), "peer".into()])
        .await
        .unwrap();
    for status in ["online", "offline"] {
        let notification = tokio::time::timeout(std::time::Duration::from_secs(2), changes.recv())
            .await
            .unwrap()
            .unwrap();
        let SdkEvent::Message(MessageEvent::PresenceChanged { event, .. }) = notification else {
            panic!("expected the presence snapshot event");
        };
        assert_eq!(event.user_id, "peer");
        assert_eq!(event.status, status);
    }

    let peer = api.get_user_presence("peer").await.unwrap();
    assert!(peer.freshness.first_sync_complete);
    assert!(!peer.is_online);
    let requests = gateway.await.unwrap();
    assert_eq!(requests[0].0, "POST /api/v1/presence/users/watch");
    assert_eq!(requests[1].0, requests[0].0);
    assert_eq!(requests[0].1, r#"{"user_ids":["peer"]}"#);
    assert_eq!(requests[1].1, r#"{"user_ids":["peer"],"cursor":"initial"}"#);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn retiring_a_session_cancels_its_idle_watch_request() {
    use crate::runtime::session::SessionEndSignal;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let signal = SessionEndSignal::new();
    let generation = Arc::new(AtomicU64::new(1));
    let api =
        presence_api(&base, "viewer", "local-device").for_session(signal.watch(&generation, 1));
    api.subscribe_user_presence(vec!["peer".into()])
        .await
        .unwrap();
    let (mut request, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    assert_ne!(
        tokio::time::timeout(Duration::from_secs(2), request.read(&mut [0; 512]))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    generation.store(2, Ordering::Release);
    signal.notify();
    tokio::time::timeout(Duration::from_secs(2), request.read_to_end(&mut Vec::new()))
        .await
        .expect("retirement must close the watch")
        .unwrap();
}

/// 登出响应的契约：`flare-api-gateway` 的 `logout_presence` 返回
/// `ApiResponse::success(LogoutPresenceHttpResponse { success })`，`ApiResponse` 省略空字段，
/// 线上就是下面这一行。以前 SDK 按 `data: ()` 解码，每次都报
/// 「parse http json failed: error decoding response body」再退回直接断开传输。
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn presence_logout_accepts_the_gateway_response() {
    let logout_ok = r#"{"code":0,"data":{"success":true}}"#;
    let (base, stub) =
        gateway_stub(vec![(200, PRESENCE_WITH_CURRENT_DEVICE), (200, logout_ok)]).await;
    let api = presence_api(&base, "alice", "dev-a");

    api.logout_user_device_presence("alice")
        .await
        .expect("gateway logout response must decode");

    let seen = stub.await.unwrap();
    assert_eq!(seen[0].0, "GET /api/v1/presence/users/alice");
    assert_eq!(seen[1].0, "POST /api/v1/presence/logout");
    let body: serde_json::Value = serde_json::from_str(&seen[1].1).unwrap();
    assert_eq!(body, serde_json::json!({"conversation_id": "conn-a"}));
}

/// Online 没结束会话（`success: false`）要报错，调用方据此退回断开传输。
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn presence_logout_not_ended_is_an_error() {
    let logout_rejected = r#"{"code":0,"data":{"success":false}}"#;
    let (base, stub) = gateway_stub(vec![
        (200, PRESENCE_WITH_CURRENT_DEVICE),
        (200, logout_rejected),
    ])
    .await;
    let api = presence_api(&base, "alice", "dev-a");

    let err = api
        .logout_user_device_presence("alice")
        .await
        .expect_err("success=false is not a logout");
    assert!(err.to_string().contains("logout presence failed"), "{err}");
    assert!(!err.to_string().contains("decoding"), "{err}");
    stub.await.unwrap();
}

#[test]
fn current_device_presence_requires_active_conversation_id() {
    let selected = current_device_presence(
        vec![
            device("device-a", "", 300),
            device("device-b", "conn-b", 100),
        ],
        "device-a",
    );

    assert!(selected.is_none());
}

#[test]
fn failed_watch_polls_back_off_to_thirty_seconds_and_reset_after_success() {
    use super::subscriptions::retry_delay;
    use crate::runtime::link::failover::Backoff;
    use std::time::Duration;

    let mut backoff = Backoff::default();
    let longest: Vec<_> = (0..6).map(|_| retry_delay(&mut backoff, 1.0)).collect();
    assert_eq!(
        longest,
        [3, 9, 27, 30, 30, 30].map(Duration::from_secs),
        "a rejected bearer must not be retried every second"
    );
    backoff.reset();
    assert_eq!(retry_delay(&mut backoff, 0.0), Duration::from_secs(1));
}
