use super::{
    merge_incoming_conversation_summary, preserve_local_remark, preserve_local_single_chat_channel,
};
use crate::domain::Conversation;
use crate::domain::conversation::model::ConversationType;

#[test]
fn stale_summary_preserves_offline_intent_and_wire_summary_excludes_it() {
    let mut local = Conversation {
        max_seq: 4,
        last_read_seq: 2,
        unread_count: 1,
        ..Default::default()
    };
    crate::domain::set_read_intent(&mut local, Some(2));
    let mut remote = Conversation {
        max_seq: 3,
        last_read_seq: 1,
        unread_count: 2,
        ..Default::default()
    };
    crate::domain::set_read_intent(&mut remote, Some(99));
    let restored = merge_incoming_conversation_summary(Some(&local), &remote);
    assert_eq!(
        (
            restored.last_read_seq,
            restored.unread_count,
            crate::domain::pending_read_seq(&restored)
        ),
        (2, 1, Some(2))
    );
    assert_eq!(
        crate::domain::pending_read_seq(&merge_incoming_conversation_summary(None, &remote)),
        None
    );
}

#[test]
fn partial_summary_preserves_classification_and_newer_membership() {
    let local = Conversation {
        business_type: "support".to_string(),
        updated_at_ts: Some(42),
        participant_version: 2,
        member_preview: vec![crate::domain::ConversationParticipant {
            user_id: "current".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut remote = Conversation {
        participant_version: 1,
        member_preview: vec![crate::domain::ConversationParticipant {
            user_id: "old".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let merged = merge_incoming_conversation_summary(Some(&local), &remote);
    assert_eq!(merged.business_type, "support");
    assert_eq!(merged.updated_at_ts, Some(42));
    assert_eq!(merged.participant_version, 2);
    assert_eq!(merged.member_preview[0].user_id, "current");

    remote.participant_version = 3;
    remote.business_type = "chat".to_string();
    let merged = merge_incoming_conversation_summary(Some(&local), &remote);
    assert_eq!(merged.business_type, "chat");
    assert_eq!(merged.participant_version, 3);
    assert_eq!(merged.member_preview[0].user_id, "old");
}

#[test]
fn the_merged_name_column_holds_neither_a_remark_nor_an_id() {
    let local = Conversation {
        conversation_id: "1A_cid".to_string(),
        conversation_type: crate::domain::conversation::model::ConversationType::Single,
        channel_id: "peer".to_string(),
        account: crate::domain::conversation::model::ConversationAccountState {
            remark: Some("好友备注".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    let incoming = Conversation {
        conversation_id: "1A_cid".to_string(),
        conversation_type: crate::domain::conversation::model::ConversationType::Single,
        channel_id: "peer".to_string(),
        display_name: "peer".to_string(),
        ..Default::default()
    };
    let merged = merge_incoming_conversation_summary(Some(&local), &incoming);
    assert_eq!(merged.account.remark.as_deref(), Some("好友备注"));
    assert_eq!(
        merged.display_name, "",
        "neither the remark nor the peer id"
    );

    let named = Conversation {
        display_name: " Peer Shop ".to_string(),
        ..incoming.clone()
    };
    let merged = merge_incoming_conversation_summary(Some(&local), &named);
    assert_eq!(merged.display_name, "Peer Shop");
    let by_id = Conversation {
        display_name: "1A_cid".to_string(),
        ..incoming
    };
    assert_eq!(
        merge_incoming_conversation_summary(None, &by_id).display_name,
        ""
    );
}

#[test]
fn preserve_remark_when_incoming_empty() {
    assert_eq!(
        preserve_local_remark(None, Some(" 备注 ")),
        Some("备注".to_string())
    );
}

#[test]
fn preserve_incoming_remark_when_present() {
    assert_eq!(
        preserve_local_remark(Some("服务端"), Some("本地")),
        Some("服务端".to_string())
    );
}

#[test]
fn explicit_empty_remark_clears_local_projection() {
    assert_eq!(preserve_local_remark(Some(""), Some("old")), None);
    assert_eq!(preserve_local_remark(None, Some("old")), Some("old".into()));
}

#[test]
fn preserve_local_single_chat_channel_when_incoming_is_display_name() {
    let channel = preserve_local_single_chat_channel(ConversationType::Single, "张三", "user_123");
    assert_eq!(channel, "user_123");
}

#[test]
fn incoming_summary_does_not_roll_back_local_read_position() {
    let local = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 310,
        last_read_seq: 310,
        unread_count: 0,
        ..Default::default()
    };
    let incoming = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 310,
        last_read_seq: 20,
        unread_count: 17,
        ..Default::default()
    };

    let merged = merge_incoming_conversation_summary(Some(&local), &incoming);

    assert_eq!(merged.max_seq, 310);
    assert_eq!(merged.last_read_seq, 310);
    assert_eq!(merged.unread_count, 0);
}

#[test]
fn incoming_empty_preview_does_not_clear_local_latest_message() {
    let local = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 100,
        last_message_id: Some("msg-100".to_string()),
        last_sender_id: Some("u2".to_string()),
        last_message_at: Some(12_000),
        last_message_preview: Some("latest".to_string()),
        ..Default::default()
    };
    let incoming = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 100,
        last_read_seq: 90,
        unread_count: 10,
        ..Default::default()
    };

    let merged = merge_incoming_conversation_summary(Some(&local), &incoming);

    assert_eq!(merged.last_message_id.as_deref(), Some("msg-100"));
    assert_eq!(merged.last_message_preview.as_deref(), Some("latest"));
    assert_eq!(merged.last_message_at, Some(12_000));
}
