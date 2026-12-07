use super::*;

fn accepted_ack(durability: SendAckDurability) -> SendAck {
    SendAck {
        client_msg_id: "client-1".to_string(),
        conversation_id: "conv-1".to_string(),
        result: Some(send_ack::Result::Accepted(SendAccepted {
            server_msg_id: "server-1".to_string(),
            conversation_seq: 7,
            server_time: 123,
            durability: durability as i32,
        })),
        ..Default::default()
    }
}
fn error_ack() -> SendAck {
    SendAck {
        client_msg_id: "client-1".to_string(),
        conversation_id: "conv-1".to_string(),
        result: Some(send_ack::Result::Error(
            flare_im_core_protocol_grpc_types::common::ErrorDetail {
                code: 13,
                reason: "MESSAGE_SEND_FAILED".to_string(),
                message: "pre_send rejected: EXAMPLE_BLOCKED".to_string(),
                track: String::new(),
            },
        )),
        ..Default::default()
    }
}
fn error_ack_with(code: i32, reason: &str, message: &str) -> SendAck {
    SendAck {
        client_msg_id: "client-1".to_string(),
        conversation_id: "conv-1".to_string(),
        result: Some(send_ack::Result::Error(
            flare_im_core_protocol_grpc_types::common::ErrorDetail {
                code,
                reason: reason.to_string(),
                message: message.to_string(),
                track: String::new(),
            },
        )),
        ..Default::default()
    }
}
#[test]
fn durable_accepted_ack_requires_persisted_boundary() {
    assert!(durable_accepted_from_ack(&accepted_ack(SendAckDurability::WalAccepted)).is_none());
    assert!(durable_accepted_from_ack(&accepted_ack(SendAckDurability::BrokerAccepted)).is_none());
    assert!(durable_accepted_from_ack(&accepted_ack(SendAckDurability::Persisted)).is_some());
}
#[test]
fn transient_or_unspecified_ack_is_not_durable() {
    assert!(
        durable_accepted_from_ack(&accepted_ack(SendAckDurability::TransientAccepted)).is_none()
    );
    assert!(durable_accepted_from_ack(&accepted_ack(SendAckDurability::Unspecified)).is_none());
}
/// 网关把 ingest 的服务不可用、超时、限流映射成这几个码（`proto_ack_error_code`）；
/// 它们稍后用同一个 client_msg_id 重发即可。拒发、无权限、应用不可用、内部错误等不重发。
#[test]
fn only_transient_ack_errors_are_retryable() {
    use flare_im_core_protocol_grpc_types::common::ErrorCode;
    for code in [
        ErrorCode::Unavailable,
        ErrorCode::Timeout,
        ErrorCode::RateLimited,
        ErrorCode::SlowDown,
        ErrorCode::NeedsRetry,
    ] {
        let ack = error_ack_with(
            code as i32,
            "SERVICE_UNAVAILABLE",
            "app runtime projection unavailable",
        );
        assert!(is_retryable_ack_error(&ack), "{code:?} must be retried");
    }
    for code in [
        ErrorCode::Unspecified,
        ErrorCode::InvalidArgument,
        ErrorCode::UnsupportedOperation,
        ErrorCode::PermissionDenied,
        ErrorCode::ResourceExhausted,
        ErrorCode::Internal,
    ] {
        let ack = error_ack_with(code as i32, "MESSAGE_SEND_FAILED", "rejected");
        assert!(!is_retryable_ack_error(&ack), "{code:?} is terminal");
    }
    assert!(!is_retryable_ack_error(&error_ack()));
    assert!(!is_retryable_ack_error(&accepted_ack(
        SendAckDurability::Persisted
    )));
}
/// 应用停用是终态：即使某一层把它包成了可重试的码，也不重发。
#[test]
fn app_unavailable_is_never_retried() {
    use flare_im_core_protocol_grpc_types::common::ErrorCode;
    for (reason, message) in [
        ("APP_UNAVAILABLE", "app suspended"),
        ("MESSAGE_SEND_FAILED", "APP_UNAVAILABLE"),
    ] {
        let ack = error_ack_with(ErrorCode::Unavailable as i32, reason, message);
        assert!(!is_retryable_ack_error(&ack));
    }
    let ack = error_ack_with(
        ErrorCode::PermissionDenied as i32,
        "APP_UNAVAILABLE",
        "APP_UNAVAILABLE",
    );
    assert!(!is_retryable_ack_error(&ack));
}
#[test]
fn error_ack_is_terminal_failure_not_accepted() {
    // 服务端 pre_send 拒发(拉黑/非好友)→ SendAck.result = Error。客户端据此判定为失败
    // (既非 accepted 也非 durable),驱动 reliable_queue::apply_ack_and_publish 走 mark_failed 分支,
    // 而非误当已送达/AwaitDurable。回归护栏:失败发送必须能被前端渲染为「发送失败/重发」。
    let ack = error_ack();
    assert!(accepted_from_ack(&ack).is_none());
    assert!(durable_accepted_from_ack(&ack).is_none());
    assert_eq!(
        error_message_from_ack(&ack).as_deref(),
        Some("pre_send rejected: EXAMPLE_BLOCKED")
    );
}
/// 服务端拒发时，结构化原因带上 `ErrorDetail.reason`：宿主按它分辨名片范围、敏感词、
/// 插件等 PreSend 拒绝，不去解析文案。
#[test]
fn a_rejected_ack_keeps_the_server_reason_as_the_machine_reason() {
    let ack = error_ack_with(
        21,
        "EXAMPLE_POLICY_REJECTED",
        "only members can share this card",
    );
    let failure = send_failure_from_ack(&ack).expect("a rejection");
    assert_eq!(failure.machine_reason, "EXAMPLE_POLICY_REJECTED");
    assert_eq!(failure.code, "PERMISSION_DENIED");
    assert_eq!(failure.message, "only members can share this card");
    assert_eq!(failure.operation, "message.send");
    assert!(!failure.retryable);
    assert_eq!(
        failure.details.get("remoteCode").map(String::as_str),
        Some("21")
    );
    assert_eq!(
        serde_json::to_value(&failure).unwrap(),
        serde_json::json!({
            "code": "PERMISSION_DENIED",
            "machineReason": "EXAMPLE_POLICY_REJECTED",
            "message": "only members can share this card",
            "operation": "message.send",
            "retryable": false,
            "kind": "rejected",
            "details": {"remoteCode": "21"}
        })
    );
    assert!(send_failure_from_ack(&accepted_ack(SendAckDurability::Persisted)).is_none());
}
/// Keep the SDK event fixture and the Core's typed send classification in sync.
#[test]
fn a_rejected_ack_matches_the_shared_send_failed_golden() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flare-im-core-sdk/sdk-spec/golden/events/send_failed_with_error.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let golden: serde_json::Value = serde_json::from_str(&text).expect("golden json");
    let error = &golden["error"];
    let ack = error_ack_with(
        error["details"]["remoteCode"]
            .as_str()
            .and_then(|code| code.parse().ok())
            .expect("remoteCode"),
        error["machineReason"].as_str().expect("machineReason"),
        error["message"].as_str().expect("message"),
    );
    let failure = send_failure_from_ack(&ack).expect("a rejection");
    // The platform decoder fixture covers the common error fields. The Core
    // also classifies the send outcome for consumers of the native event.
    let mut expected = error.clone();
    expected["kind"] = serde_json::json!("rejected");
    assert_eq!(serde_json::to_value(&failure).unwrap(), expected);
    assert_eq!(
        error_message_from_ack(&ack).as_deref(),
        golden["reason"].as_str()
    );
}
