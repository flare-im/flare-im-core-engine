use super::*;

#[test]
fn storage_roundtrip_keeps_raw_content_and_retention_without_changing_app_json() {
    let mut message = IMMessage::new(Default::default());
    message.server_id = "m".into();
    message.client_msg_id = "local".into();
    message.conversation_id = "c".into();
    message.encoded_content = crate::domain::content::ContentBuilder::text("raw content")
        .build()
        .encode();
    message.retention_policy = Some(MessageRetentionPolicy::default());
    message.retention_state = Some(MessageRetentionState {
        lifecycle: 2,
        content_visibility: 1,
        ..Default::default()
    });
    let app_json = serde_json::to_value(&message).unwrap();
    assert!(app_json.get("retentionState").is_none());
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
