use super::Conversation;

#[test]
fn conversation_serializes_canonical_camel_case_identity() {
    let conversation = Conversation::from_conversation_id("1ATESTCIDVALUE001".to_string());
    let value = serde_json::to_value(&conversation).expect("serialize conversation");

    assert_eq!(value["conversationId"], "1ATESTCIDVALUE001");
    assert!(value.get("conversation_id").is_none());
}

#[test]
fn conversation_repairs_blank_channel_id_for_wire_snapshots() {
    let mut conversation = Conversation::from_conversation_id("2AGROUPCIDVALUE01".to_string());

    assert!(conversation.normalize_channel_id_for_wire());
    assert_eq!(conversation.channel_id, "2AGROUPCIDVALUE01");

    let value = serde_json::to_value(&conversation).expect("serialize conversation");
    assert_eq!(value["channelId"], "2AGROUPCIDVALUE01");
}

#[test]
fn conversation_serializes_absent_optional_fields_as_missing() {
    let conversation = Conversation::from_conversation_id("1ATESTCIDVALUE001".to_string());
    let value = serde_json::to_value(&conversation).expect("serialize conversation");

    for key in [
        "remark",
        "description",
        "lastMessageId",
        "lastSenderId",
        "lastMessageAt",
        "lastMessagePreview",
        "lastMessage",
        "updatedAtTs",
        "draft",
        "badge",
        "role",
    ] {
        assert!(
            value.get(key).is_none(),
            "{key} must be omitted when absent"
        );
    }
}

/// `title` is on every conversation and `name` on every member the SDK hands over;
/// `lastSender` only when there is a latest message.
#[test]
fn conversation_wire_always_carries_the_title_and_member_names() {
    use crate::domain::{ConversationParticipantView, ConversationView};

    let mut conversation = ConversationView::from_record(Conversation::from_conversation_id(
        "1ATESTCIDVALUE001".to_string(),
    ));
    conversation.member_preview = vec![ConversationParticipantView {
        user_id: "u_ann".to_string(),
        nickname: "Ann".to_string(),
        name: crate::domain::resolve_person_name(
            "u_ann",
            &crate::domain::PersonNameCandidates {
                member_nickname: "Ann",
                ..Default::default()
            },
            Some(super::ConversationType::Group),
        ),
        ..Default::default()
    }];
    let value = serde_json::to_value(&conversation).expect("serialize conversation");

    assert_eq!(
        value["title"],
        serde_json::json!({"kind": "unnamed", "entity": "person", "idTail": ""})
    );
    assert!(value.get("lastSender").is_none());
    assert_eq!(
        value["memberPreview"][0]["name"],
        serde_json::json!({"kind": "named", "text": "Ann", "source": "memberNickname"})
    );
}

#[test]
fn conversation_type_from_str_accepts_only_wire_names() {
    use super::ConversationType;

    assert_eq!(ConversationType::from("single"), ConversationType::Single);
    assert_eq!(ConversationType::from("channel"), ConversationType::Channel);
    assert_eq!(ConversationType::from("1"), ConversationType::Unspecified);
    assert_eq!(
        ConversationType::from("conversation_type_single"),
        ConversationType::Unspecified
    );
}

#[test]
fn fanout_policy_keeps_small_groups_on_write_path() {
    use super::{ConversationFanoutMode, ConversationType};

    assert_eq!(
        ConversationType::Group.fanout_mode_with_threshold(999, 1000),
        ConversationFanoutMode::FanOutOnWrite
    );
    assert_eq!(
        ConversationType::Group.fanout_mode_with_threshold(1000, 1000),
        ConversationFanoutMode::FanOutOnRead
    );
}

#[test]
fn channel_and_broadcast_use_shared_read_timeline() {
    use super::{ConversationFanoutMode, ConversationType};

    for conversation_type in [ConversationType::Channel, ConversationType::Broadcast] {
        let policy = conversation_type.timeline_policy(0, None);

        assert_eq!(policy.fanout_mode, ConversationFanoutMode::FanOutOnRead);
        assert!(policy.shared_timeline);
        assert!(policy.attention_scoped_subscription);
        assert!(policy.member_presence_aggregation);
        assert!(!policy.materialize_member_table);
    }
}
