use super::*;

#[test]
fn unread_state_needs_attention_only_with_unread_mentions() {
    let mut conversation = Conversation {
        unread_count: 3,
        mention_count: 1,
        ..Conversation::default()
    };
    let state = ConversationUnreadState::of(&conversation);
    assert!(state.mention_me && state.has_unread && state.needs_attention);
    conversation.unread_count = 0;
    let state = ConversationUnreadState::of(&conversation);
    assert!(state.mention_me && !state.has_unread && !state.needs_attention);
}

fn conversation(unread: u32) -> Conversation {
    Conversation {
        conversation_id: format!("c-{unread}"),
        unread_count: unread,
        ..Default::default()
    }
}

#[test]
fn plain_conversations_count_all_their_unread() {
    assert_eq!(total_unread(&[conversation(3), conversation(4)]), 7);
}

#[test]
fn a_muted_conversation_without_mentions_counts_nothing() {
    let muted = Conversation {
        is_muted: true,
        ..conversation(9)
    };
    assert_eq!(unread_counted_in_total(&muted), 0);
    assert_eq!(total_unread(&[muted, conversation(2)]), 2);
}

#[test]
fn a_muted_conversation_counts_only_its_mentions() {
    let muted = Conversation {
        is_muted: true,
        mention_count: 2,
        mention_me: true,
        ..conversation(9)
    };
    assert_eq!(unread_counted_in_total(&muted), 2);
}

#[test]
fn mentions_never_count_beyond_the_unread() {
    let muted = Conversation {
        is_muted: true,
        mention_count: 5,
        ..conversation(1)
    };
    assert_eq!(unread_counted_in_total(&muted), 1);
    let read = Conversation {
        is_muted: true,
        mention_count: 3,
        ..conversation(0)
    };
    assert_eq!(unread_counted_in_total(&read), 0);
}

#[test]
fn a_mention_flag_without_a_count_counts_one() {
    let muted = Conversation {
        is_muted: true,
        mention_me: true,
        ..conversation(4)
    };
    assert_eq!(unread_counted_in_total(&muted), 1);
}

#[test]
fn archived_conversations_count_nothing() {
    let archived = Conversation {
        is_archived: true,
        ..conversation(6)
    };
    assert_eq!(total_unread(&[archived, conversation(1)]), 1);
}
