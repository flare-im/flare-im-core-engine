use super::*;

#[test]
fn summary_rejects_unknown_preview_type() {
    let summary = ConversationSummary {
        last_message: Some(MessagePreview {
            r#type: -1,
            ..Default::default()
        }),
        ..Default::default()
    };
    let error = Conversation::try_from(summary).unwrap_err();
    assert_eq!(error.code(), Some(crate::ErrorCode::InvalidParameter));
    assert!(error.to_string().contains("lastMessage.type"));
}

#[test]
fn summary_conversion_populates_persisted_last_message_fields() {
    let conversation = Conversation::try_from(ConversationSummary {
        conversation_id: "conv-1".to_string(),
        conversation_type: "single".to_string(),
        max_conversation_seq: 7,
        last_message: Some(MessagePreview {
            message_id: "msg-7".to_string(),
            sender_id: "u2".to_string(),
            text: "latest".to_string(),
            created_at: 12_345,
            ..Default::default()
        }),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(conversation.last_message_id.as_deref(), Some("msg-7"));
    assert_eq!(conversation.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(conversation.last_message_preview.as_deref(), Some("latest"));
    assert_eq!(conversation.last_message_at, Some(12_345));
}
#[test]
fn summary_conversion_drops_impossible_peer_read_seq() {
    let mut summary = ConversationSummary {
        conversation_id: "conv-1".to_string(),
        conversation_type: "single".to_string(),
        max_conversation_seq: 7,
        ..Default::default()
    };
    summary
        .attributes
        .insert("peer_read_seq".to_string(), "999999".to_string());

    let conversation = Conversation::try_from(summary).unwrap();

    assert_eq!(conversation.peer_read_seq, 0);
    assert_eq!(
        conversation.ext.get("peer_read_seq").map(String::as_str),
        Some("0")
    );
}

#[test]
fn summary_written_back_drops_local_attributes() {
    let mut conversation = Conversation::from_conversation_id("conv-1".to_string());
    conversation
        .ext
        .insert("_local.read_intent".to_string(), "9".to_string());
    assert!(
        ConversationSummary::from(&conversation)
            .attributes
            .keys()
            .all(|name| !name.starts_with("_local."))
    );
}
