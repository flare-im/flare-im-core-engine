use super::runs::should_repair_operation_only_gap;
use super::{
    is_cold_start_tail_snapshot, max_applied_event_prefix_seq, request_sync_page_with_retry,
};
use crate::error::{CoreSdkError, ErrorCode};
use flare_im_core_protocol::common::ack::Payload as AckPayload;
use flare_im_core_protocol::common::{ConversationSyncSlice, SyncSliceItem};

fn remote_error_frame(
    code: flare_im_core_protocol::common::ErrorCode,
) -> flare_im_transport::protocol::Frame {
    use flare_im_core_protocol::common::{CustomData, DataPacket, data_packet};
    use flare_im_transport::protocol::{Reliability, builder};
    use prost::Message;
    let packet = DataPacket {
        payload: Some(data_packet::Payload::UserCustom(CustomData {
            r#type: "error".into(),
            payload: b"owned typed sync refusal".to_vec(),
            attributes: std::collections::HashMap::from([
                ("error_code".into(), (code as i32).to_string()),
                ("error_reason".into(), "OWNED_SYNC_BOUNDARY_TEST".into()),
            ]),
        })),
    };
    let command = builder::data_message(
        "owned-sync-boundary".into(),
        packet.encode_to_vec(),
        None,
        None,
    );
    builder::frame_with_payload_command(command, Reliability::AtLeastOnce)
}

fn assert_original_error(actual: &CoreSdkError, expected: &CoreSdkError) {
    assert_eq!(actual.code(), expected.code());
    assert_eq!(actual.reason(), expected.reason());
    let actual = actual.as_localized().unwrap();
    let expected = expected.as_localized().unwrap();
    assert_eq!(actual.details, expected.details);
    assert_eq!(actual.params, expected.params);
    assert_eq!(actual.timestamp, expected.timestamp);
}

#[tokio::test]
async fn sync_page_permission_denied_is_not_retried_and_keeps_the_original_error() {
    let mut original = CoreSdkError::localized(ErrorCode::PermissionDenied, "not a group member");
    if let CoreSdkError::Localized {
        details, params, ..
    } = &mut original
    {
        *details = Some("policy track is retained".into());
        *params = Some(std::collections::HashMap::from([(
            "scope".into(),
            "group".into(),
        )]));
    }
    let mut requests = 0;
    let error = request_sync_page_with_retry("5Agroup", || {
        requests += 1;
        std::future::ready(Err(original.clone()))
    })
    .await
    .unwrap_err();
    assert_eq!(
        requests, 1,
        "a permanent refusal must not create a retry storm"
    );
    assert_original_error(&error, &original);
}

#[tokio::test]
async fn sync_page_authentication_and_business_refusals_are_immediate() {
    for code in [
        ErrorCode::AuthenticationFailed,
        ErrorCode::AuthenticationExpired,
        ErrorCode::AuthenticationInvalid,
        ErrorCode::AuthenticationRequired,
        ErrorCode::TokenInvalid,
        ErrorCode::TokenExpired,
        ErrorCode::InvalidParameter,
        ErrorCode::OperationNotSupported,
        ErrorCode::UserNotFound,
        ErrorCode::UserBlocked,
    ] {
        let original = CoreSdkError::localized(code, "permanent request refusal");
        let mut requests = 0;
        let error = request_sync_page_with_retry("5Agroup", || {
            requests += 1;
            std::future::ready(Err(original.clone()))
        })
        .await
        .unwrap_err();
        assert_eq!(requests, 1, "{code}");
        assert_original_error(&error, &original);
    }
}

#[tokio::test]
async fn sync_page_timeout_retries_are_bounded_and_never_become_denial() {
    for code in [
        ErrorCode::OperationTimeout,
        ErrorCode::ConnectionTimeout,
        ErrorCode::NetworkTimeout,
        ErrorCode::ServiceUnavailable,
        ErrorCode::GeneralError,
    ] {
        let original = CoreSdkError::localized(code, "transport did not return a page");
        let mut requests = 0;
        let error = request_sync_page_with_retry("5Agroup", || {
            requests += 1;
            std::future::ready(Err(original.clone()))
        })
        .await
        .unwrap_err();
        assert_eq!(requests, 3, "{code}");
        assert_original_error(&error, &original);
        assert_ne!(error.code(), Some(ErrorCode::PermissionDenied));
    }
}

#[tokio::test]
async fn sync_page_temporary_failure_can_recover_within_the_same_request_budget() {
    let mut requests = 0;
    let response = request_sync_page_with_retry("5Agroup", || {
        requests += 1;
        std::future::ready(if requests < 3 {
            Err(CoreSdkError::timeout("temporary timeout"))
        } else {
            Ok(None)
        })
    })
    .await
    .unwrap();
    assert_eq!(requests, 3);
    assert!(response.is_none());
}

#[tokio::test]
async fn sync_page_denial_after_a_temporary_failure_stops_and_is_not_hidden() {
    let original = CoreSdkError::localized(ErrorCode::PermissionDenied, "membership ended");
    let mut requests = 0;
    let error = request_sync_page_with_retry("5Agroup", || {
        requests += 1;
        std::future::ready(Err(if requests == 1 {
            CoreSdkError::timeout("temporary timeout")
        } else {
            original.clone()
        }))
    })
    .await
    .unwrap_err();
    assert_eq!(requests, 2);
    assert_original_error(&error, &original);
}

#[tokio::test]
async fn production_sync_parser_and_adapter_do_not_retry_numeric_auth_or_business_refusals() {
    use crate::infrastructure::transport::socket::PacketSender;
    use flare_im_core_protocol::common::ErrorCode as ProtoErrorCode;
    for (code, expected) in [
        (
            ProtoErrorCode::PermissionDenied,
            ErrorCode::PermissionDenied,
        ),
        (
            ProtoErrorCode::Unauthenticated,
            ErrorCode::AuthenticationFailed,
        ),
        (ProtoErrorCode::InvalidArgument, ErrorCode::InvalidParameter),
        // The SDK's general display category is not permission nor a transport retry.
        (ProtoErrorCode::AlreadyExists, ErrorCode::GeneralError),
        (ProtoErrorCode::Conflict, ErrorCode::GeneralError),
        (ProtoErrorCode::Cancelled, ErrorCode::GeneralError),
    ] {
        let frame = remote_error_frame(code);
        let mut requests = 0;
        let error = request_sync_page_with_retry("5Agroup", || {
            requests += 1;
            std::future::ready(
                PacketSender::decode_sync_response_frame(&frame)
                    .map(crate::infrastructure::protocol::wire::sync::single_page),
            )
        })
        .await
        .unwrap_err();
        assert_eq!(
            requests, 1,
            "{code:?}: actual numeric error envelope is permanent"
        );
        assert_eq!(error.code(), Some(expected));
        assert_eq!(error.reason(), "owned typed sync refusal");
        assert_eq!(
            error.as_localized().unwrap().details.as_deref(),
            Some("OWNED_SYNC_BOUNDARY_TEST")
        );
    }
}

#[tokio::test]
async fn production_sync_parser_and_adapter_keep_numeric_timeout_as_timeout() {
    use crate::infrastructure::transport::socket::PacketSender;
    use flare_im_core_protocol::common::ErrorCode as ProtoErrorCode;
    for (code, expected) in [
        (ProtoErrorCode::Timeout, ErrorCode::OperationTimeout),
        (ProtoErrorCode::Unavailable, ErrorCode::ServiceUnavailable),
    ] {
        let frame = remote_error_frame(code);
        let mut requests = 0;
        let error = request_sync_page_with_retry("5Agroup", || {
            requests += 1;
            std::future::ready(
                PacketSender::decode_sync_response_frame(&frame)
                    .map(crate::infrastructure::protocol::wire::sync::single_page),
            )
        })
        .await
        .unwrap_err();
        assert_eq!(requests, 3, "{code:?}");
        assert_eq!(error.code(), Some(expected));
        assert_ne!(error.code(), Some(ErrorCode::PermissionDenied));
        assert_eq!(error.reason(), "owned typed sync refusal");
    }
}

fn make_event(seq: u64) -> flare_im_core_protocol::common::Event {
    flare_im_core_protocol::common::Event {
        conversation_seq: seq,
        ..Default::default()
    }
}

#[test]
fn event_prefix_progresses_with_sparse_seq_when_prefix_applied() {
    let events = vec![make_event(1184), make_event(1191), make_event(1202)];
    let safe = max_applied_event_prefix_seq(0, &events, &[1184, 1191, 1202]);
    assert_eq!(safe, 1202);
}

#[test]
fn event_prefix_stops_on_first_not_applied_event() {
    let events = vec![make_event(1184), make_event(1191), make_event(1202)];
    let safe = max_applied_event_prefix_seq(0, &events, &[1184, 1202]);
    assert_eq!(safe, 1184);
}

#[test]
fn event_prefix_keeps_known_seq_when_no_events() {
    let safe = max_applied_event_prefix_seq(77, &[], &[]);
    assert_eq!(safe, 77);
}

#[test]
fn cold_start_tail_page_is_recognised_as_snapshot() {
    // 线上现场：本地库空、远端游标 42，于是从 0 拉；服务端回 tail（首条 seq=3）。
    // 从 0 起算连续位点必然是 0 —— 必须认成快照，否则游标永远停在 0。
    assert!(is_cold_start_tail_snapshot(0, "", true, 0, 42));
}

#[test]
fn ordinary_incremental_pages_are_not_mistaken_for_snapshots() {
    // 有游标 → 是续拉，不是冷启。
    assert!(!is_cold_start_tail_snapshot(0, "seq:42", true, 0, 42));
    // 从非 0 位点续拉。
    assert!(!is_cold_start_tail_snapshot(12, "", true, 0, 42));
    // 空页：没东西可采信，不能据此把游标抬到水位。
    assert!(!is_cold_start_tail_snapshot(0, "", false, 0, 42));
    // 页面真的从 seq 1 开始且连续 → 走正常增量路径。
    assert!(!is_cold_start_tail_snapshot(0, "", true, 6, 42));
    // 服务端没有水位可采信。
    assert!(!is_cold_start_tail_snapshot(0, "", true, 0, 0));
}

#[test]
fn build_read_ack_uses_typed_payload() {
    let ack = crate::infrastructure::protocol::wire::sync_request::read_ack(
        "device-1", "conv-1", 42, 1000,
    );
    assert_eq!(ack.ack_at, Some(1000));

    match ack.payload {
        Some(AckPayload::Read(read)) => {
            assert_eq!(read.conversation_id, "conv-1");
            assert_eq!(read.read_seq, 42);
            assert_eq!(read.device_id.as_deref(), Some("device-1"));
            assert_eq!(read.ack_id, ack.ack_id);
        }
        other => panic!("expected AckPayload::Read, got {other:?}"),
    }
}

#[test]
fn operation_only_repair_runs_for_non_zero_cursor_without_progress() {
    assert!(should_repair_operation_only_gap(3, 3, 3));
    assert!(!should_repair_operation_only_gap(0, 0, 0));
    assert!(!should_repair_operation_only_gap(3, 3, 4));
}

#[test]
fn snapshot_cursor_watermark_extracts_ms_from_paging_and_plain_forms() {
    use crate::infrastructure::protocol::wire::sync::cursor_watermark_ms;
    // 分页游标 "ms|cid" → 取 ms（旧 parse::<u64> 得 0，列表游标从不前进）。
    assert_eq!(cursor_watermark_ms("2000|conv-9"), 2000);
    // 纯 ms 回显 → 原样。
    assert_eq!(cursor_watermark_ms("1735"), 1735);
    // 空/非法 → 0（调用方跳过保存，不倒退游标）。
    assert_eq!(cursor_watermark_ms(""), 0);
    assert_eq!(cursor_watermark_ms("abc|c1"), 0);
}

#[test]
fn message_watermark_requires_known_seq_at_or_below_checkpoint() {
    use crate::domain::sync::policy::watermark_provably_clean;
    // This comparison only covers the summary's message sequence.
    assert!(watermark_provably_clean(10, 10));
    assert!(watermark_provably_clean(10, 12));
    // 水位领先位点 → 必须查。
    assert!(!watermark_provably_clean(13, 12));
    // 水位未知(0) → 保守照拉。
    assert!(!watermark_provably_clean(0, 12));
}

#[test]
fn offline_summary_checks_cached_previews_once_per_process_start() {
    use crate::domain::sync::model::{StartupClass, SyncRunContext};
    use crate::domain::{Conversation, SyncPolicy};

    let startup = StartupClass::Warm.startup_sync_run().for_background_phase();
    let reconnect = SyncRunContext::reconnect().for_background_phase();
    let mut row = Conversation {
        max_seq: 10,
        last_message_id: Some("s10".into()),
        ..Default::default()
    };
    for checked in [10, 12] {
        assert!(SyncPolicy::should_query_critical_events(
            &row,
            checked,
            startup.reason
        ));
        assert!(!SyncPolicy::should_query_critical_events(
            &row,
            checked,
            reconnect.reason
        ));
    }
    assert!(SyncPolicy::should_query_critical_events(
        &row,
        9,
        reconnect.reason
    ));
    row.visible_after_seq = 10;
    assert!(!SyncPolicy::should_query_critical_events(
        &row,
        10,
        startup.reason
    ));
    row.visible_after_seq = 0;
    row.last_message_id = None;
    assert!(!SyncPolicy::should_query_critical_events(
        &row,
        10,
        startup.reason
    ));
}

#[test]
fn snapshot_cutover_triggers_on_stale_or_hint_recovery() {
    use crate::infrastructure::protocol::wire::sync::snapshot_cutover_required;
    use flare_im_core_protocol::common::{SyncRecoveryHint, SyncSessionHints, SyncStaleContext};

    assert!(!snapshot_cutover_required(None, None));

    let refetch_stale = SyncStaleContext {
        recommended_action: SyncRecoveryHint::RefetchSnapshot as i32,
        ..Default::default()
    };
    assert!(snapshot_cutover_required(Some(&refetch_stale), None));

    let resync_stale = SyncStaleContext {
        recommended_action: SyncRecoveryHint::ResyncConversation as i32,
        ..Default::default()
    };
    assert!(snapshot_cutover_required(Some(&resync_stale), None));

    let replay_ok = SyncStaleContext {
        recommended_action: SyncRecoveryHint::ReplayEvents as i32,
        ..Default::default()
    };
    assert!(!snapshot_cutover_required(Some(&replay_ok), None));

    let hint_resync = SyncSessionHints {
        recovery_hint: SyncRecoveryHint::ResyncConversation as i32,
        ..Default::default()
    };
    assert!(snapshot_cutover_required(None, Some(&hint_resync)));

    let hint_none = SyncSessionHints::default();
    assert!(!snapshot_cutover_required(None, Some(&hint_none)));
}

#[test]
fn multi_conversation_slice_reuses_single_page_shape() {
    let slice = ConversationSyncSlice {
        conversation_id: "conv-1".to_string(),
        items: vec![SyncSliceItem {
            conversation_seq: 7,
            ..Default::default()
        }],
        max_conversation_seq: 9,
        next_cursor: "next".to_string(),
        has_more: true,
    };

    let single = crate::domain::sync::SyncPage::from(slice);

    assert_eq!(single.conversation_id, "conv-1");
    assert_eq!(single.entries.len(), 1);
    assert_eq!(single.entries[0].conversation_seq, 7);
    assert_eq!(single.max_conversation_seq, 9);
    assert_eq!(single.next_cursor, "next");
    assert!(single.has_more);
}

/// 后台被平台拉起的热启动补的是断线期间的消息（会提醒）；只有首次登录拉的算历史（不提醒）。
#[test]
fn warm_start_pages_are_catch_up_and_first_login_pages_are_history() {
    use crate::domain::notification::port::InboundDelivery;
    use crate::domain::sync::model::SyncRunContext;
    assert_eq!(
        super::incoming_pages::page_delivery(&SyncRunContext::warm_start()),
        InboundDelivery::CatchUp
    );
    assert_eq!(
        super::incoming_pages::page_delivery(&SyncRunContext::reconnect()),
        InboundDelivery::CatchUp
    );
    assert_eq!(
        super::incoming_pages::page_delivery(&SyncRunContext::initial_login()),
        InboundDelivery::HistoryReplay
    );
}
