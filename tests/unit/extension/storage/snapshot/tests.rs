use super::*;

#[test]
fn storage_roundtrip_keeps_raw_content_and_retention_separate_from_app_projection() {
    let message = IMMessage {
        server_id: "m".into(),
        client_msg_id: "local".into(),
        conversation_id: "c".into(),
        encoded_content: crate::content::ContentBuilder::text("raw content")
            .build()
            .encode(),
        retention_policy: Some(MessageRetentionPolicy::default()),
        retention_state: Some(MessageRetentionState {
            lifecycle: 2,
            content_visibility: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    let app_json = serde_json::to_value(&message).unwrap();
    assert_eq!(app_json["retentionState"]["lifecycle"], "active");
    assert_eq!(app_json["retentionState"]["contentVisibility"], "available");
    assert!(app_json.get("encodedContent").is_none());
    let snapshot = serde_json::to_value(StoredMessage::from(message.clone())).unwrap();
    let decoded: StoredMessage = crate::json::from_value(snapshot.clone()).unwrap();
    let restored = IMMessage::try_from(decoded).unwrap();
    assert_eq!(restored.encoded_content, message.encoded_content);
    assert_eq!(restored.retention_policy, message.retention_policy);
    assert_eq!(restored.retention_state, message.retention_state);
    let mut corrupt = snapshot;
    corrupt["retentionState"] = serde_json::json!([255]);
    let corrupt: StoredMessage = crate::json::from_value(corrupt).unwrap();
    assert!(IMMessage::try_from(corrupt).is_err());
    let pending = PendingSendVo {
        client_msg_id: "local".into(),
        conversation_id: "c".into(),
        message: message.clone(),
        enqueued_at_ms: 1,
    };
    let json = serde_json::to_value(StoredPendingSend::from(pending)).unwrap();
    let decoded: StoredPendingSend = crate::json::from_value(json).unwrap();
    assert_eq!(
        PendingSendVo::try_from(decoded)
            .unwrap()
            .message
            .encoded_content,
        message.encoded_content
    );
}

#[test]
fn older_app_card_snapshots_restore_the_complete_projection_from_wire() {
    use crate::domain::{Elem, MessageType};
    use flare_im_core_protocol::common::{
        AppCardContent, MessageContent, message_content::Content,
    };

    let wire = MessageContent {
        content: Some(Content::AppCard(AppCardContent {
            card_type: "example.card".into(),
            title: "Title".into(),
            subtitle: "Subtitle".into(),
            summary: "Summary".into(),
            payload_schema: "example.card/1".into(),
            payload: vec![0, 1, 255],
            ..Default::default()
        })),
    };
    let mut row = serde_json::to_value(StoredMessage::from(IMMessage {
        message_type: MessageType::AppCard,
        encoded_content: wire.encode_to_vec(),
        ..Default::default()
    }))
    .unwrap();
    row["content"] = serde_json::json!({
        "contentType": "custom", "type": "example.card", "payload": [0, 1, 255],
        "description": "Summary", "metadata": {}
    });
    let stored: StoredMessage = crate::json::from_value(row).unwrap();
    let restored = IMMessage::try_from(stored).unwrap();
    let Some(Elem::AppCard(card)) = restored.content else {
        panic!("stored AppCard must recover its full envelope");
    };
    assert_eq!(card.subtitle, "Subtitle");
    assert_eq!(card.payload_schema, "example.card/1");
    assert_eq!(card.payload, [0, 1, 255]);
}
