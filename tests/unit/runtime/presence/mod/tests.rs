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
            "userId": "alice",
            "isOnline": true,
            "status": "online",
            "lastSeenMs": 42,
            "devices": [{
                "deviceId": "d1",
                "platform": "web",
                "model": "Mac",
                "osVersion": "14",
                "lastActiveTimeMs": 99,
                "priority": 2,
                "tokenVersion": 7,
                "connectionQuality": {
                    "rttMs": 12,
                    "packetLossRate": 0.25,
                    "lastMeasuredAt": 42,
                    "networkType": "wifi",
                    "signalStrength": 4
                },
                "conversationId": "c1",
                "gatewayId": "gw1",
                "serverId": "srv1"
            }]
        }"#;
    let dto: UserPresenceDto = serde_json::from_str(json).expect("deserialize presence dto");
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
        "0",
        EventBus::new(),
    )
}

/// 在线状态查询里的当前设备（登出按它的 conversationId 走）。
#[cfg(not(target_arch = "wasm32"))]
const PRESENCE_WITH_CURRENT_DEVICE: &str = r#"{"code":0,"data":{
        "userId":"alice","isOnline":true,"status":"online","lastSeenMs":1,
        "devices":[{"deviceId":"dev-a","platform":"pc","model":"m","osVersion":"1",
            "lastActiveTimeMs":1,"priority":1,"tokenVersion":1,"connectionQuality":null,
            "conversationId":"conn-a","gatewayId":"gw","serverId":"srv"}]}}"#;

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
    assert_eq!(body, serde_json::json!({"conversationId": "conn-a"}));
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
