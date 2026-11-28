use super::*;

fn error_frame(error_code: Option<&str>, text: &str, reason: Option<&str>) -> Frame {
    let mut attributes = HashMap::new();
    if let Some(code) = error_code {
        attributes.insert("error_code".into(), code.into());
    }
    if let Some(reason) = reason {
        attributes.insert("error_reason".into(), reason.into());
    }
    let packet = DataPacket {
        payload: Some(DataPacketPayload::UserCustom(CustomData {
            r#type: "error".into(),
            payload: text.as_bytes().to_vec(),
            attributes,
        })),
    };
    let command =
        builder::data_message("owned-sync-test".into(), packet.encode_to_vec(), None, None);
    builder::frame_with_payload_command(command, Reliability::AtLeastOnce)
}

#[test]
fn typed_sync_error_frames_preserve_official_codes_and_readable_payloads() {
    for (wire, expected) in [
        (
            ProtoErrorCode::PermissionDenied,
            ErrorCode::PermissionDenied,
        ),
        (
            ProtoErrorCode::Unauthenticated,
            ErrorCode::AuthenticationFailed,
        ),
        (ProtoErrorCode::InvalidArgument, ErrorCode::InvalidParameter),
        (ProtoErrorCode::Timeout, ErrorCode::OperationTimeout),
        (ProtoErrorCode::Unavailable, ErrorCode::ServiceUnavailable),
        (ProtoErrorCode::AlreadyExists, ErrorCode::GeneralError),
        (ProtoErrorCode::Conflict, ErrorCode::GeneralError),
        (ProtoErrorCode::Cancelled, ErrorCode::GeneralError),
    ] {
        let code = (wire as i32).to_string();
        let frame = error_frame(
            Some(&code),
            "original readable wire error",
            Some("GROUP_ACCESS_DENIED"),
        );
        let error = PacketSender::decode_sync_response_frame(&frame).unwrap_err();
        assert_eq!(error.code(), Some(expected), "{wire:?}");
        assert_eq!(error.reason(), "original readable wire error");
        let localized = error.as_localized().unwrap();
        assert_eq!(localized.details.as_deref(), Some("GROUP_ACCESS_DENIED"));
        assert_eq!(
            localized
                .params
                .unwrap()
                .get(PacketSender::SYNC_REMOTE_ERROR_CODE_PARAM),
            Some(&code)
        );
    }
}

#[test]
fn legacy_malformed_or_unknown_sync_codes_cannot_be_guessed_as_permission_denied() {
    for code in [
        None,
        Some(""),
        Some("21junk"),
        Some("PERMISSION_DENIED"),
        Some("2004"),
        Some("999"),
        Some("2147483648"),
        Some("-21"),
        Some("+21"),
        Some("0"),
        Some("1"),
        Some("1000"),
    ] {
        let text = "PERMISSION_DENIED: text is not a typed authorization proof";
        let frame = error_frame(code, text, Some("PERMISSION_DENIED"));
        let error = PacketSender::decode_sync_response_frame(&frame).unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::GeneralError), "{code:?}");
        assert_eq!(error.reason(), text);
        assert!(error.as_localized().unwrap().params.is_none());
    }
}

#[test]
fn normal_sync_responses_remain_typed_sync_responses() {
    let packet = DataPacket {
        payload: Some(DataPacketPayload::SyncResponse(SyncRes::default())),
    };
    let command = builder::data_message(
        "owned-success-test".into(),
        packet.encode_to_vec(),
        None,
        None,
    );
    let frame = builder::frame_with_payload_command(command, Reliability::AtLeastOnce);
    assert!(
        PacketSender::decode_sync_response_frame(&frame)
            .unwrap()
            .payload
            .is_none()
    );
}

/// 断线时 flare-im-transport 的发送返回 `NOT_CONNECTED`（SDK 关掉了发送前重连）：原样交给调用方，
/// 不再改成 `CONNECTION_FAILED`（直发与同步请求都是）。
#[test]
fn not_connected_is_kept_for_direct_sends_and_sync_requests() {
    let not_connected = || {
        CoreSdkError::localized(
            ErrorCode::NotConnected,
            "not connected; reconnect_on_send is off, reconnecting is left to the caller",
        )
    };
    for fallback in [ErrorCode::ConnectionFailed, ErrorCode::GeneralError] {
        let mapped = frame_send_error(not_connected(), fallback);
        assert_eq!(mapped.code(), Some(ErrorCode::NotConnected), "{mapped}");
        assert!(
            mapped.to_string().contains("reconnect_on_send is off"),
            "{mapped}"
        );
    }
    // 被服务端以结束会话的原因踢掉之后同样是 NOT_CONNECTED，原因在文本开头
    let ended = CoreSdkError::localized(
        ErrorCode::NotConnected,
        "DEVICE_CONFLICT: the server ended this session; not reconnecting",
    );
    let mapped = frame_send_error(ended, ErrorCode::ConnectionFailed);
    assert_eq!(mapped.code(), Some(ErrorCode::NotConnected));
    assert!(mapped.to_string().contains("DEVICE_CONFLICT"));
}

/// 连接、网络超时与发送超时一样是 `OPERATION_TIMEOUT`；其余错误按调用方给的兜底码。
#[test]
fn other_send_errors_map_by_cause() {
    let timeout = frame_send_error(
        CoreSdkError::connection_timeout("Negotiation timeout"),
        ErrorCode::ConnectionFailed,
    );
    assert_eq!(timeout.code(), Some(ErrorCode::OperationTimeout));
    assert!(timeout.to_string().contains("Negotiation timeout"));

    let write_failed =
        frame_send_error(CoreSdkError::io("broken pipe"), ErrorCode::ConnectionFailed);
    assert_eq!(write_failed.code(), Some(ErrorCode::ConnectionFailed));
    assert!(write_failed.to_string().contains("broken pipe"));

    let sync_failed = frame_send_error(
        CoreSdkError::protocol_error("Response channel closed"),
        ErrorCode::GeneralError,
    );
    assert_eq!(sync_failed.code(), Some(ErrorCode::GeneralError));
}

/// 还没建连（没有 flare-im-transport 客户端）时直发返回 `NOT_CONNECTED`。
#[tokio::test]
async fn a_direct_send_without_a_client_is_not_connected() {
    let sender = PacketSender::new(
        Arc::new(Mutex::new(None)),
        Arc::new(crate::infrastructure::protocol::ProtobufCodec),
    );
    let err = sender
        .send_ack(&Ack::default())
        .await
        .expect_err("no client");
    assert_eq!(err.code(), Some(ErrorCode::NotConnected), "{err}");
}

/// 没有连接时状态上报与送达确认同样是 `NOT_CONNECTED`：不记进补发账本，也不算一次活动。
#[tokio::test]
async fn reach_signals_without_a_client_are_not_connected() {
    let sender = PacketSender::new(
        Arc::new(Mutex::new(None)),
        Arc::new(crate::infrastructure::protocol::ProtobufCodec),
    );
    let err = sender
        .send_device_state(&DeviceStateReport::default())
        .await
        .expect_err("no client");
    assert_eq!(err.code(), Some(ErrorCode::NotConnected), "{err}");
    let err = sender
        .send_delivery_acks(vec![ConversationAck {
            conversation_id: "c1".into(),
            last_delivered_seq: 3,
            ..Default::default()
        }])
        .await
        .expect_err("no client");
    assert_eq!(err.code(), Some(ErrorCode::NotConnected), "{err}");
    assert_eq!(sender.replay_acks_since(0).await, 0);
    assert_eq!(sender.last_activity_ms(), 0);
}
