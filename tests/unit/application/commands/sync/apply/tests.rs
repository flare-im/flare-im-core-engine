use super::{
    is_hidden_internal_conversation, local_message_sync_start_seq, remote_conversation_target_seq,
    should_sync_messages_for_unread_delta,
};
use crate::domain::Conversation;

#[test]
fn local_sync_start_ignores_polluted_cursor_ahead_of_local_messages() {
    assert_eq!(local_message_sync_start_seq(100, 0, 0), 0);
    assert_eq!(local_message_sync_start_seq(100, 12, 0), 12);
}

#[test]
fn local_sync_start_uses_persisted_cursor_when_materialized() {
    assert_eq!(local_message_sync_start_seq(80, 100, 0), 80);
}

#[test]
fn local_sync_start_respects_local_clear_floor() {
    assert_eq!(local_message_sync_start_seq(0, 0, 50), 50);
    assert_eq!(local_message_sync_start_seq(80, 100, 90), 90);
}

#[test]
fn conversation_sync_target_infers_tail_from_unread_state() {
    let stale_summary = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 1,
        last_read_seq: 0,
        unread_count: 2,
        ..Default::default()
    };
    assert_eq!(remote_conversation_target_seq(&stale_summary), 2);

    let read_based_tail = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 1,
        last_read_seq: 10,
        unread_count: 2,
        ..Default::default()
    };
    assert_eq!(remote_conversation_target_seq(&read_based_tail), 12);

    let normal_summary = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 20,
        last_read_seq: 10,
        unread_count: 0,
        ..Default::default()
    };
    assert_eq!(remote_conversation_target_seq(&normal_summary), 20);
}

#[test]
fn unread_increase_forces_message_sync() {
    assert!(should_sync_messages_for_unread_delta(0, 1));
    assert!(should_sync_messages_for_unread_delta(1, 2));
    assert!(!should_sync_messages_for_unread_delta(2, 2));
    assert!(!should_sync_messages_for_unread_delta(2, 1));
}

#[test]
fn hidden_conversation_filter_rejects_blank_and_internal_ids() {
    assert!(is_hidden_internal_conversation(""));
    assert!(is_hidden_internal_conversation("   "));
    assert!(is_hidden_internal_conversation("inbox:user-1"));
    assert!(!is_hidden_internal_conversation("conv-1"));
}
