use super::{
    DeliveryLocalSnapshot, InFlightReconcileDecision, IncomingMessageConvergenceDecision,
    MessageDeliveryService, PendingDispatchDecision, RetryDecision, SendFailure,
};
use crate::domain::message::model::{IMMessage, MessageStatus};

/// 暂时性拒绝与发送失败共用一份预算：`max_retries` 是一条消息的总尝试次数。
#[test]
fn retryable_ack_errors_share_the_bounded_retry_budget() {
    assert_eq!(
        MessageDeliveryService::decide_retryable_ack_error(0, 3),
        RetryDecision::Retry {
            next_retry_count: 1
        }
    );
    assert_eq!(
        MessageDeliveryService::decide_retryable_ack_error(1, 3),
        RetryDecision::Retry {
            next_retry_count: 2
        }
    );
    assert!(matches!(
        MessageDeliveryService::decide_retryable_ack_error(2, 3),
        RetryDecision::Fail { .. }
    ));
    assert!(matches!(
        MessageDeliveryService::decide_retryable_ack_error(0, 1),
        RetryDecision::Fail { .. }
    ));
}

#[test]
fn retryable_ack_backoff_doubles_with_jitter_and_is_capped() {
    assert_eq!(
        MessageDeliveryService::retryable_ack_backoff_bounds_ms(1),
        (800, 1_200)
    );
    assert_eq!(
        MessageDeliveryService::retryable_ack_backoff_bounds_ms(2),
        (1_600, 2_400)
    );
    assert_eq!(
        MessageDeliveryService::retryable_ack_backoff_bounds_ms(3),
        (3_200, 4_800)
    );
    assert_eq!(
        MessageDeliveryService::retryable_ack_backoff_bounds_ms(6),
        (24_000, 30_000)
    );
    assert_eq!(
        MessageDeliveryService::retryable_ack_backoff_bounds_ms(u32::MAX),
        (24_000, 30_000)
    );
}

#[test]
fn local_send_failures_carry_a_local_code_and_no_machine_reason() {
    let timeout = SendFailure::local_reason(super::REASON_TIMEOUT_AFTER_RETRIES);
    assert_eq!(timeout.code, "OPERATION_TIMEOUT");
    assert_eq!(timeout.machine_reason, "");
    assert_eq!(timeout.message, super::REASON_TIMEOUT_AFTER_RETRIES);
    let other = SendFailure::local_reason(super::REASON_PENDING_ANOTHER_ACCOUNT);
    assert_eq!(other.code, "MESSAGE_SEND_FAILED");
    assert_eq!(other.machine_reason, "");
}

#[test]
fn mark_failed_sets_failed_status_and_local_state() {
    // mark_failed 必须产出 proto MessageStatus::Failed(4) + local_state.failed,
    // 前端 messageStateToNumber 据此显示失败/重发指示(而非单勾已送达)。
    let mut msg = IMMessage::new(flare_proto::common::Message::default());
    msg.client_msg_id = "client-1".to_string();
    msg.status = MessageStatus::Sent as i32;
    msg.local_state.sending = true;

    let failed = MessageDeliveryService::mark_failed(&msg);
    assert_eq!(failed.status, MessageStatus::Failed as i32);
    assert!(failed.local_state.failed);
    assert!(!failed.local_state.sending);
}

#[test]
fn pending_dispatch_drops_cross_account_entry() {
    let decision = MessageDeliveryService::decide_pending_dispatch("u1", "c1", "u2", None, 0, 3);

    assert!(matches!(
        decision,
        PendingDispatchDecision::DropAsCrossAccount { .. }
    ));
}

#[test]
fn pending_dispatch_drops_terminal_local_entry() {
    let local = DeliveryLocalSnapshot {
        status: MessageStatus::Sent as i32,
        server_id: "s1".to_string(),
        seq: 1,
        conversation_id: "c1".to_string(),
    };
    let decision =
        MessageDeliveryService::decide_pending_dispatch("u1", "c1", "u1", Some(&local), 0, 3);

    assert_eq!(decision, PendingDispatchDecision::DropAsTerminal);
}

#[test]
fn timeout_decision_retries_before_max() {
    let decision = MessageDeliveryService::decide_timeout_expiry(1, 3);

    assert_eq!(
        decision,
        RetryDecision::Retry {
            next_retry_count: 2
        }
    );
}

#[test]
fn reconcile_in_flight_synthesizes_ack_for_sent_like_local() {
    let local = DeliveryLocalSnapshot {
        status: MessageStatus::Sent as i32,
        server_id: "server-1".to_string(),
        seq: 9,
        conversation_id: "c1".to_string(),
    };

    let decision = MessageDeliveryService::reconcile_in_flight(Some(&local), "client-1");

    match decision {
        InFlightReconcileDecision::SynthesizeAck { snapshot } => {
            assert_eq!(snapshot.server_id, "server-1");
            assert_eq!(snapshot.seq, 9);
        }
        _ => panic!("expected synthetic ack decision"),
    }
}

#[test]
fn incoming_ack_requires_the_same_conversation_and_sender() {
    let mut local = IMMessage::new(Default::default());
    local.server_id = "local".into();
    local.client_msg_id = "local".into();
    local.sender_id = "me".into();
    local.conversation_id = "c".into();
    local.local_state.is_local = true;
    let mut incoming = local.clone();
    incoming.server_id = "server".into();
    assert_eq!(
        MessageDeliveryService::decide_incoming_message_convergence(
            "me",
            &incoming,
            Some(&local),
            None
        ),
        IncomingMessageConvergenceDecision::MergePendingAndAck
    );
    incoming.conversation_id = "other".into();
    assert_eq!(
        MessageDeliveryService::decide_incoming_message_convergence(
            "me",
            &incoming,
            Some(&local),
            None
        ),
        IncomingMessageConvergenceDecision::EmitReceived
    );
    incoming.conversation_id = "c".into();
    local.sender_id = "other".into();
    assert_eq!(
        MessageDeliveryService::decide_incoming_message_convergence(
            "me",
            &incoming,
            Some(&local),
            None
        ),
        IncomingMessageConvergenceDecision::EmitReceived
    );
}

#[test]
fn incoming_duplicate_by_server_id_is_dropped() {
    let mut incoming = IMMessage::new(flare_proto::common::Message::default());
    incoming.server_id = "server-1".to_string();
    incoming.sender_id = "u2".to_string();

    let decision = MessageDeliveryService::decide_incoming_message_convergence(
        "u1",
        &incoming,
        None,
        Some(&incoming),
    );

    assert_eq!(decision, IncomingMessageConvergenceDecision::DropDuplicate);
}

#[test]
fn incoming_server_backed_created_status_is_normalized_to_sent() {
    let mut incoming = IMMessage::new(flare_proto::common::Message::default());
    incoming.server_id = "server-1".to_string();
    incoming.conversation_seq = 7;
    incoming.status = MessageStatus::Created as i32;

    MessageDeliveryService::normalize_incoming_server_state(&mut incoming);

    assert_eq!(incoming.status, MessageStatus::Sent as i32);

    let mut local_only = IMMessage::new(flare_proto::common::Message::default());
    local_only.status = MessageStatus::Created as i32;

    MessageDeliveryService::normalize_incoming_server_state(&mut local_only);

    assert_eq!(local_only.status, MessageStatus::Created as i32);
}

#[test]
fn incoming_self_echo_is_send_ack_not_read_receipt() {
    let mut local = IMMessage::new(flare_proto::common::Message::default());
    local.client_msg_id = "client-1".to_string();
    local.server_id = "client-1".to_string();
    local.sender_id = "u1".to_string();
    local.status = MessageStatus::Created as i32;
    local.is_read = false;
    local.local_state.sending = true;
    local.local_state.is_local = true;
    local.local_state.sort_ts = 42;

    let mut incoming = IMMessage::new(flare_proto::common::Message::default());
    incoming.client_msg_id = "client-1".to_string();
    incoming.server_id = "server-1".to_string();
    incoming.sender_id = "u1".to_string();
    incoming.conversation_seq = 7;
    incoming.status = MessageStatus::Persisted as i32;
    incoming.is_read = true;

    let merged = MessageDeliveryService::merge_incoming_as_sent(Some(&local), &incoming);

    assert_eq!(merged.server_id, "server-1");
    assert_eq!(merged.conversation_seq, 7);
    assert_eq!(merged.status, MessageStatus::Sent as i32);
    assert!(!merged.is_read);
    assert!(!merged.local_state.sending);
    assert!(!merged.local_state.is_local);
    assert_eq!(merged.local_state.sort_ts, 42);
}

#[test]
fn send_ack_sanitizer_never_preserves_read_state() {
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.status = MessageStatus::Persisted as i32;
    message.is_read = true;
    message.local_state.sending = true;
    message.local_state.is_local = true;

    let sanitized = MessageDeliveryService::sanitize_send_ack_message(&message);

    assert_eq!(sanitized.status, MessageStatus::Sent as i32);
    assert!(!sanitized.is_read);
    assert!(!sanitized.local_state.sending);
    assert!(!sanitized.local_state.is_local);
}
