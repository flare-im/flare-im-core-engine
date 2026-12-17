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

/// r20（X7）：角标单一公式（I6）。引擎的未读总数回放规则 crate 的角标向量
/// （`flare-im-notify-rules/tests/vectors/badge.json`），与服务端闸门回放同一份、得到同样的值。
#[test]
fn the_unread_total_follows_the_shared_badge_vectors() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flare-im-notify-rules/tests/vectors/badge.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let vectors: serde_json::Value = serde_json::from_str(&text).expect("badge vectors");
    assert_eq!(vectors["format"], 1);
    let mut mismatches = Vec::new();
    for case in vectors["cases"].as_array().expect("cases") {
        let input = &case["input"];
        let flag = |key: &str| input[key].as_bool().expect(key);
        let count = |key: &str| u32::try_from(input[key].as_u64().expect(key)).unwrap();
        let mentions = count("mentions");
        let mut conversation = Conversation {
            is_archived: flag("archived"),
            is_muted: flag("muted"),
            is_mention_only: Some(flag("mention_only")),
            mention_count: mentions,
            mention_me: mentions > 0,
            ..conversation(count("unread"))
        };
        // 超大群用例：给了成员数的是群，「全部消息通知」记在 ext 里。
        if let Some(members) = input["group_members"].as_u64() {
            conversation.conversation_type = ConversationType::Group;
            conversation.members_count = u32::try_from(members).unwrap();
            crate::domain::set_notify_all(&mut conversation, flag("notify_all"));
        }
        let expected = case["expect"]["weight"].as_u64().expect("weight");
        let name = case["name"].as_str().unwrap_or_default();
        let weight = unread_counted_in_total(&conversation);
        // 视图的 `notify_all` 由查询组装时从 ext 填（`conversation_view.rs`），这里照做。
        let notify_all = crate::domain::notify_all(&conversation);
        let mut view = ConversationView::from_record(conversation);
        view.notify_all = notify_all;
        let view_weight = view.unread_counted_in_total();
        for (side, got) in [("record", weight), ("view", view_weight)] {
            if u64::from(got) != expected {
                mismatches.push(format!("{name}: engine {side} {got}, formula {expected}"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "X7: the engine unread total disagrees with the shared badge vectors: {mismatches:?}"
    );
}
