use super::ConversationReadService;
use crate::domain::Conversation;

#[test]
fn mark_read_zero_keeps_current_read_position() {
    let service = ConversationReadService;
    let conversation = Conversation {
        max_seq: 50,
        last_read_seq: 10,
        unread_count: 5,
        ..Default::default()
    };

    let decision = service.plan_mark_read(&conversation, 80, 0);

    assert_eq!(decision.next_read_seq, 10);
    assert_eq!(decision.unread_count, 5);
}

#[test]
fn mark_read_non_zero_is_clamped_by_effective_max_seq() {
    let service = ConversationReadService;
    let conversation = Conversation {
        max_seq: 50,
        last_read_seq: 10,
        unread_count: 5,
        ..Default::default()
    };

    let decision = service.plan_mark_read(&conversation, 80, 999);

    assert_eq!(decision.next_read_seq, 80);
    assert_eq!(decision.unread_count, 0);
}
