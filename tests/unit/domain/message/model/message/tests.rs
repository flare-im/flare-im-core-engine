use super::{IMMessage, MessageLocalState, MessageStatus};
use crate::domain::content::model::message_elem::{Elem, LinkCardElem, TextElem};
use flare_im_core_protocol::common::Message as ProtoMessage;
use std::collections::HashMap;

#[test]
fn message_enums_round_trip_through_existing_numeric_contracts() {
    use crate::domain::conversation::model::ConversationType;
    use crate::domain::message::model::{MessageSource, MessageType};

    let wire = ProtoMessage {
        conversation_type: 2,
        source: 3,
        message_type: 15,
        status: 5,
        ..Default::default()
    };
    let message = IMMessage::try_from(wire.clone()).unwrap();
    assert_eq!(message.conversation_type, ConversationType::Group);
    assert_eq!(message.source, MessageSource::Bot);
    assert_eq!(message.message_type, MessageType::RichText);
    assert_eq!(message.status(), MessageStatus::Recalled);
    assert!(message.is_recalled);

    let encoded = message.to_proto();
    assert_eq!(encoded.conversation_type, wire.conversation_type);
    assert_eq!(encoded.source, wire.source);
    assert_eq!(encoded.message_type, wire.message_type);
    assert_eq!(encoded.status, wire.status);

    let json = serde_json::to_value(&message).unwrap();
    assert_eq!(json["conversationType"], 2);
    assert_eq!(json["source"], 3);
    assert_eq!(json["messageType"], 15);
    assert_eq!(json["status"], 5);
    let decoded = IMMessage::from_json_value(json).unwrap();
    assert_eq!(decoded.conversation_type, message.conversation_type);
    assert_eq!(decoded.source, message.source);
    assert_eq!(decoded.message_type, message.message_type);
    assert_eq!(decoded.status, message.status);
}

#[test]
fn unknown_message_enums_report_the_field_at_both_input_boundaries() {
    type ProtoEnumField = fn(&mut ProtoMessage) -> &mut i32;
    let cases: [(&str, ProtoEnumField); 4] = [
        ("conversationType", |message| &mut message.conversation_type),
        ("source", |message| &mut message.source),
        ("messageType", |message| &mut message.message_type),
        ("status", |message| &mut message.status),
    ];
    let valid_json = serde_json::to_value(IMMessage::default()).unwrap();
    for (field, member) in cases {
        let mut wire = ProtoMessage::default();
        *member(&mut wire) = -1;
        let error = IMMessage::try_from(wire).unwrap_err();
        assert_eq!(error.code(), Some(crate::ErrorCode::InvalidParameter));
        assert!(error.to_string().contains(field));

        let mut json = valid_json.clone();
        json[field] = serde_json::json!(-1);
        let error = IMMessage::from_json_value(json).unwrap_err();
        assert!(error.to_string().contains(field));
    }
}

#[test]
fn only_the_typed_server_edit_watermark_is_trusted() {
    let mut wire = ProtoMessage {
        last_edit_seq: 20,
        ..Default::default()
    };
    wire.attributes
        .insert("lastEditEventSeq".into(), "999".into());
    let message = IMMessage::try_from(wire).unwrap();
    assert_eq!(message.attributes["lastEditEventSeq"], "20");
    let sent = message.to_proto();
    assert_eq!(sent.last_edit_seq, 0);
    assert!(!sent.attributes.contains_key("lastEditEventSeq"));
}

#[test]
fn event_clocks_are_local_state_and_cannot_be_supplied_over_the_wire() {
    let mut proto = ProtoMessage::default();
    proto
        .attributes
        .insert("lastMarkEventSeq".into(), "1000".into());
    proto
        .attributes
        .insert("lastReactionEventSeq:u:👍".into(), "1000".into());
    proto
        .attributes
        .insert("lastEditEventSeq".into(), "1000".into());
    proto.attributes.insert("markType".into(), "2".into());
    let mut message = IMMessage::try_from(proto).unwrap();
    assert!(!message.attributes.contains_key("lastMarkEventSeq"));
    assert!(!message.attributes.contains_key("lastReactionEventSeq:u:👍"));
    assert!(!message.attributes.contains_key("lastEditEventSeq"));
    assert_eq!(
        message.attributes.get("markType").map(String::as_str),
        Some("2")
    );
    message
        .attributes
        .insert("lastMarkEventSeq".into(), "20".into());
    let local: IMMessage = serde_json::from_value(serde_json::to_value(&message).unwrap()).unwrap();
    assert_eq!(
        local.attributes.get("lastMarkEventSeq").map(String::as_str),
        Some("20")
    );
    assert!(!local.to_proto().attributes.contains_key("lastMarkEventSeq"));
}

#[test]
fn reaction_entry_parses_both_userids_and_user_ids() {
    // 契约为 camelCase userIds；同时容错旧服务端的 snake_case user_ids，
    // 否则同步后对端反应会因 user 列表解析为空而被清空（历史缺陷）。
    let camel = r#"[{"emoji":"👽","userIds":["u1","u2"],"count":2}]"#;
    let snake = r#"[{"emoji":"👽","user_ids":["u1","u2"],"count":2}]"#;
    for raw in [camel, snake] {
        let mut attrs = std::collections::HashMap::new();
        attrs.insert(super::REACTIONS_JSON_KEY.to_string(), raw.to_string());
        let r = super::parse_reactions_from_attributes(&attrs);
        assert_eq!(r.len(), 1, "raw={raw}");
        assert_eq!(r[0].emoji, "👽");
        assert_eq!(
            r[0].user_ids,
            vec!["u1".to_string(), "u2".to_string()],
            "user list must parse for raw={raw}"
        );
        assert_eq!(r[0].count, 2);
    }
}

#[test]
fn reaction_change_keeps_projection_order_stable() {
    let mut message = IMMessage::default();
    message.apply_reaction_change("u2", "👍", super::ReactionAction::Add as i32);
    message.apply_reaction_change("u1", "👍", super::ReactionAction::Add as i32);
    message.apply_reaction_change("u3", "🎉", super::ReactionAction::Add as i32);

    assert_eq!(
        message
            .reactions
            .iter()
            .map(|reaction| reaction.emoji.as_str())
            .collect::<Vec<_>>(),
        vec!["🎉", "👍"]
    );
    let thumbs = message
        .reactions
        .iter()
        .find(|reaction| reaction.emoji == "👍")
        .expect("thumbs reaction");
    assert_eq!(thumbs.user_ids, vec!["u1".to_string(), "u2".to_string()]);
    assert_eq!(thumbs.count, 2);
}

fn message(client_msg_id: &str, server_id: &str, seq: u64, created_at: u64) -> IMMessage {
    IMMessage::try_from(ProtoMessage {
        server_id: server_id.to_string(),
        client_msg_id: client_msg_id.to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "user-1".to_string(),
        conversation_seq: seq,
        created_at: created_at as i64,
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn plugin_card_state_never_crosses_the_wire() {
    let envelope = serde_json::json!({
        "pluginId": "example.poll",
        "contributionId": "example.poll.card",
        "schemaVersion": 1,
        "summary": "Poll",
        "payload": {"pollId": "poll-1"}
    });
    let mut attributes = HashMap::new();
    attributes.insert(super::PLUGIN_STATE_JSON_KEY.to_string(), "{}".to_string());
    attributes.insert(
        super::PLUGIN_STATE_VERSION_KEY.to_string(),
        u64::MAX.to_string(),
    );
    attributes.insert("other".to_string(), "kept".to_string());
    let inbound = IMMessage::try_from(ProtoMessage {
        server_id: "server-1".to_string(),
        attributes,
        content: Some(flare_im_core_protocol::common::MessageContent {
            content: Some(
                flare_im_core_protocol::common::message_content::Content::AppCard(
                    flare_im_core_protocol::common::AppCardContent {
                        app_id: "example.poll".to_string(),
                        card_type: "flare.plugin.message.v1".to_string(),
                        payload: serde_json::to_vec(&envelope).unwrap(),
                        ..Default::default()
                    },
                ),
            ),
        }),
        ..Default::default()
    })
    .unwrap();
    assert!(inbound.plugin_message_state().is_none());
    assert_eq!(
        inbound.attributes.len(),
        1,
        "a sender cannot preset card state"
    );
    assert_eq!(
        inbound
            .plugin_message()
            .map(|message| message.contribution_id),
        Some("example.poll.card".to_string())
    );
    let mut without_cache = inbound.clone();
    without_cache.encoded_content.clear();
    assert!(without_cache.plugin_message().is_some());

    let mut local = inbound;
    local.attributes.insert(
        super::PLUGIN_STATE_JSON_KEY.to_string(),
        r#"{"status":"claimed"}"#.to_string(),
    );
    local
        .attributes
        .insert(super::PLUGIN_STATE_VERSION_KEY.to_string(), "4".to_string());
    assert_eq!(
        local.plugin_message_state().map(|state| state.version),
        Some(4)
    );
    assert!(
        !local
            .to_proto()
            .attributes
            .contains_key(super::PLUGIN_STATE_JSON_KEY)
    );
}

#[test]
fn only_an_app_card_is_a_plugin_card_never_a_custom_of_the_same_type() {
    use flare_im_core_protocol::common::{
        AppCardContent, CustomContent, ForwardContent, ForwardItem, MessageContent,
        message_content::Content,
    };
    let envelope = serde_json::to_vec(&serde_json::json!({
        "pluginId": "example.poll", "contributionId": "example.poll.card",
        "schemaVersion": 1, "summary": "[Poll] Lunch?",
        "payload": {"pollId": "poll-1", "anonymous": true}
    }))
    .unwrap();
    let forged_content = || MessageContent {
        content: Some(Content::Custom(CustomContent {
            r#type: "flare.plugin.message.v1".to_string(),
            payload: envelope.clone(),
            description: "[Poll] Lunch?".to_string(),
            ..Default::default()
        })),
    };
    let forged = IMMessage::try_from(ProtoMessage {
        server_id: "server-2".to_string(),
        content: Some(forged_content()),
        ..Default::default()
    })
    .unwrap();
    assert!(forged.plugin_message().is_none());
    // Unknown content, not the Custom form renderers draw as a card.
    let Some(Elem::Placeholder(placeholder)) = forged.content.as_ref() else {
        panic!("{:?}", forged.content);
    };
    assert_eq!(
        placeholder.reason,
        crate::domain::content::model::message_elem::UNSUPPORTED_CONTENT_REASON
    );
    assert!(placeholder.payload.is_empty() && placeholder.fallback_text.is_empty());
    // The wire form decides, even with the card projection put back in its place.
    let mut dressed = forged.clone();
    dressed.content = Some(Elem::Custom(
        crate::domain::content::model::message_elem::CustomElem {
            r#type: "flare.plugin.message.v1".to_string(),
            payload: envelope.clone(),
            description: String::new(),
            metadata: HashMap::new(),
        },
    ));
    assert!(dressed.plugin_message().is_none());
    // The message itself is kept as it came.
    assert!(matches!(
        forged.to_proto().content.and_then(|c| c.content),
        Some(Content::Custom(custom)) if custom.r#type == "flare.plugin.message.v1"
    ));
    // Inside a forward the same Custom is unknown content too.
    let forward = IMMessage::try_from(ProtoMessage {
        content: Some(MessageContent {
            content: Some(Content::Forward(ForwardContent {
                items: vec![ForwardItem {
                    content: Some(forged_content()),
                    ..Default::default()
                }],
                ..Default::default()
            })),
        }),
        ..Default::default()
    })
    .unwrap();
    let Some(Elem::Forward(forward)) = forward.content.as_ref() else {
        panic!("{:?}", forward.content);
    };
    assert!(matches!(
        forward.items[0].content.as_deref(),
        Some(Elem::Placeholder(_))
    ));
    // The platform's APP_CARD with the same envelope is the card.
    let card = IMMessage::try_from(ProtoMessage {
        server_id: "server-1".to_string(),
        content: Some(MessageContent {
            content: Some(Content::AppCard(AppCardContent {
                app_id: "example.poll".to_string(),
                card_type: "flare.plugin.message.v1".to_string(),
                payload: envelope,
                ..Default::default()
            })),
        }),
        ..Default::default()
    })
    .unwrap();
    assert!(matches!(
        card.content.as_ref(),
        Some(Elem::Custom(custom)) if custom.r#type == "flare.plugin.message.v1"
    ));
    assert_eq!(
        card.plugin_message().map(|m| m.contribution_id),
        Some("example.poll.card".to_string())
    );
}

#[test]
fn plugin_shared_state_comes_from_the_wire_and_never_goes_back() {
    let mut attributes = HashMap::new();
    attributes.insert(
        super::PLUGIN_SHARED_STATE_JSON_KEY.to_string(),
        r#"{"counts":[2,1]}"#.to_string(),
    );
    attributes.insert(
        super::PLUGIN_SHARED_STATE_VERSION_KEY.to_string(),
        "7".to_string(),
    );
    let inbound = IMMessage::try_from(ProtoMessage {
        server_id: "server-1".to_string(),
        attributes,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(inbound.plugin_shared_state_version(), 7);
    assert!(
        inbound.plugin_shared_state(None).is_none(),
        "history carries no entity: the card's own entity is needed"
    );
    let state = inbound
        .plugin_shared_state(Some("poll-1"))
        .expect("Core's snapshot is kept");
    assert_eq!((state.entity.as_str(), state.version), ("poll-1", 7));

    let mut stored = inbound.clone();
    stored.attributes.insert(
        super::PLUGIN_SHARED_ENTITY_KEY.to_string(),
        "poll-1".to_string(),
    );
    assert_eq!(
        stored.plugin_shared_state(Some("other")).unwrap().entity,
        "poll-1",
        "the stored entity wins; the view then drops a mismatching layer"
    );
    let outbound = stored.to_proto();
    assert!(
        [
            super::PLUGIN_SHARED_STATE_JSON_KEY,
            super::PLUGIN_SHARED_STATE_VERSION_KEY,
            super::PLUGIN_SHARED_ENTITY_KEY
        ]
        .iter()
        .all(|key| !outbound.attributes.contains_key(*key)),
        "a client never authors shared state"
    );

    let mut corrupt = inbound;
    corrupt.attributes.insert(
        super::PLUGIN_SHARED_STATE_JSON_KEY.to_string(),
        r#"{"nested":{"a":1}}"#.to_string(),
    );
    assert!(corrupt.plugin_shared_state(Some("poll-1")).is_none());
}

#[test]
fn timeline_key_uses_server_id_after_ack() {
    let mut pending = message("client-1", "", 0, 100);
    let before_ack = pending.timeline_key();

    pending.server_id = "server-1".to_string();
    pending.conversation_seq = 9;
    pending.created_at = 200;

    assert_eq!(before_ack, "client:client-1");
    assert_eq!(pending.timeline_key(), "server:server-1");
}

#[test]
fn row_keys_keep_confirmed_identities_separate_and_migrate_the_ack() {
    let mut pending = message("client-1", "client-1", 0, 100);
    pending.local_state.is_local = true;
    assert_eq!(pending.row_key(), "client:client-1");
    pending.server_id = "server-1".into();
    pending.conversation_seq = 9;
    assert_eq!(pending.row_key(), "server:server-1");
    let other = message("client-1", "server-2", 10, 100);
    assert_ne!(pending.row_key(), other.row_key());
    assert_eq!(other.row_key(), other.timeline_key());
}

#[test]
fn timeline_sort_keeps_local_pending_after_sequenced_history() {
    let history = message("client-history", "server-history", 10, 5_000);
    let mut pending = message("client-pending", "", 0, 1_000);
    pending.local_state = MessageLocalState {
        sending: true,
        failed: false,
        is_local: true,
        uploading: false,
        upload_progress: 0,
        sort_ts: 1_000,
        pending_uploads: Vec::new(),
        send_original: false,
    };

    let mut messages = [pending, history];
    messages.sort_by(IMMessage::compare_for_timeline_asc);

    assert_eq!(messages[0].server_id, "server-history");
    assert_eq!(messages[1].client_msg_id, "client-pending");
}

#[test]
fn latest_window_uses_local_sort_time_for_pending_messages() {
    let history = message("client-history", "server-history", 10, 5_000);
    let mut pending = message("client-pending", "", 0, 1_000);
    pending.local_state = MessageLocalState {
        sending: true,
        failed: false,
        is_local: true,
        uploading: false,
        upload_progress: 0,
        sort_ts: 9_000,
        pending_uploads: Vec::new(),
        send_original: false,
    };

    let mut messages = [history, pending];
    messages.sort_by(IMMessage::compare_for_latest_window_desc);

    assert_eq!(messages[0].client_msg_id, "client-pending");
    assert_eq!(messages[0].timeline_sort_ts(), 9_000);
}

#[test]
fn failed_local_message_does_not_pin_after_newer_server_messages() {
    let newer_server = message("client-new", "server-new", 11, 12_000);
    let mut failed = message("client-failed", "client-failed", 0, 9_000);
    failed.status = MessageStatus::Failed;
    failed.local_state = MessageLocalState {
        sending: false,
        failed: true,
        is_local: true,
        uploading: false,
        upload_progress: 100,
        sort_ts: 9_000,
        pending_uploads: Vec::new(),
        send_original: false,
    };

    let mut messages = [newer_server, failed];
    messages.sort_by(IMMessage::compare_for_timeline_asc);

    assert_eq!(messages[0].client_msg_id, "client-failed");
    assert_eq!(messages[1].server_id, "server-new");
    assert!(!messages[0].is_local_pending_for_timeline());
}

#[test]
fn display_time_prefers_server_time_after_ack_and_local_time_for_pending() {
    let mut acked = message("client-1", "server-1", 7, 10_000);
    acked.local_state.sort_ts = 99_000;
    assert_eq!(acked.display_time_ms(), 10_000);

    let mut pending = message("client-2", "", 0, 10_000);
    pending.local_state = MessageLocalState {
        sending: true,
        failed: false,
        is_local: true,
        uploading: false,
        upload_progress: 0,
        sort_ts: 99_000,
        pending_uploads: Vec::new(),
        send_original: false,
    };
    assert_eq!(pending.display_time_ms(), 99_000);
}

#[test]
fn latest_window_uses_sequence_for_acknowledged_messages_despite_future_local_sort_time() {
    let mut skewed_old = message("client-old", "server-old", 10, 1_000);
    skewed_old.local_state = MessageLocalState {
        sending: false,
        failed: false,
        is_local: false,
        uploading: false,
        upload_progress: 0,
        sort_ts: 99_999,
        pending_uploads: Vec::new(),
        send_original: false,
    };
    let newest = message("client-new", "server-new", 11, 2_000);

    let mut messages = [skewed_old, newest];
    messages.sort_by(IMMessage::compare_for_latest_window_desc);

    assert_eq!(messages[0].server_id, "server-new");
    assert_eq!(messages[1].timeline_sort_ts(), 1_000);
}

#[test]
fn serialized_message_exposes_timeline_contract() {
    let mut pending = message("client-pending", "", 0, 1_000);
    pending.local_state = MessageLocalState {
        sending: true,
        failed: false,
        is_local: true,
        uploading: false,
        upload_progress: 0,
        sort_ts: 9_000,
        pending_uploads: Vec::new(),
        send_original: false,
    };

    let value = serde_json::to_value(&pending).expect("serialize message");

    assert_eq!(value["timelineKey"], "client:client-pending");
    assert_eq!(value["timelineSortTs"], 9_000);
    assert_eq!(value["localState"]["sending"], true);
    assert_eq!(value["localState"]["isLocal"], true);
    assert!(value.get("timeline_key").is_none());
    assert!(value.get("local_state").is_none());
}

/// `sender` is on every message the SDK hands over, even one no view has projected:
/// the send-time snapshot, else structured unnamed. A host that sends a message back
/// without it still decodes.
#[test]
fn serialized_message_always_carries_the_sender_name() {
    let unnamed = message("client-1", "server-1", 7, 1_000);
    let value = serde_json::to_value(&unnamed).expect("serialize message");
    assert_eq!(
        value["sender"],
        serde_json::json!({"kind": "unnamed", "entity": "person", "idTail": "er-1"})
    );

    let named = IMMessage::try_from(ProtoMessage {
        sender_id: "user-1".to_string(),
        sender_name: "Alice".to_string(),
        ..Default::default()
    })
    .unwrap();
    let value = serde_json::to_value(&named).expect("serialize message");
    assert_eq!(
        value["sender"],
        serde_json::json!({"kind": "named", "text": "Alice", "source": "snapshot"})
    );

    let mut sent_back = value;
    sent_back.as_object_mut().unwrap().remove("sender");
    let decoded = IMMessage::from_json_value(sent_back).expect("decode without sender");
    assert_eq!(
        serde_json::to_value(&decoded).expect("serialize message")["sender"],
        serde_json::json!({"kind": "named", "text": "Alice", "source": "snapshot"}),
        "a message read without its sender carries the send-time snapshot"
    );
}

#[test]
fn serialized_message_omits_absent_optional_fields() {
    let msg = message("client-1", "server-1", 7, 1_000);
    let value = serde_json::to_value(&msg).expect("serialize message");

    for key in ["content", "replyTo", "quotePreview"] {
        assert!(
            value.get(key).is_none(),
            "{key} must be omitted when absent"
        );
    }
}

#[test]
fn serialized_message_uses_camel_case_and_preserves_opaque_map_keys() {
    let mut msg = message("client-1", "server-1", 7, 1_000);
    msg.conversation_type = crate::domain::conversation::model::ConversationType::Single;
    msg.channel_id = "channel-1".to_string();
    msg.message_type = super::MessageType::Text;
    msg.content = Some(Elem::Text(TextElem {
        text: "hello".to_string(),
        mentions: vec![],
    }));
    msg.attributes = HashMap::from([("my_custom_key".to_string(), "keep".to_string())]);
    msg.extensions = HashMap::from([("bin_custom_key".to_string(), vec![1, 2, 3])]);

    let value = serde_json::to_value(&msg).expect("serialize message");

    assert_eq!(value["clientMsgId"], "client-1");
    assert_eq!(value["conversationId"], "conv-1");
    assert_eq!(value["conversationSeq"], 7);
    assert_eq!(value["createdAt"], 1_000);
    assert_eq!(value["messageType"], 1);
    assert_eq!(value["content"]["contentType"], "text");
    assert_eq!(value["attributes"]["my_custom_key"], "keep");
    assert_eq!(
        value["extensions"]["bin_custom_key"],
        serde_json::json!([1, 2, 3])
    );
    assert!(value.get("client_msg_id").is_none());
    assert!(value.get("conversation_seq").is_none());
    assert!(value.get("created_at").is_none());
    assert!(value.get("message_type").is_none());
}

#[test]
fn elem_tag_field_is_camel_case_but_tag_values_remain_stable() {
    let elem = Elem::LinkCard(LinkCardElem {
        url: "https://flare.test".to_string(),
        title: "Flare".to_string(),
        description: "IM".to_string(),
        thumbnail_url: "https://flare.test/t.png".to_string(),
        site_name: "Flare".to_string(),
    });

    let value = serde_json::to_value(&elem).expect("serialize elem");

    assert_eq!(value["contentType"], "link_card");
    assert_eq!(value["thumbnailUrl"], "https://flare.test/t.png");
    assert_eq!(value["siteName"], "Flare");
    assert!(value.get("content_type").is_none());
    assert!(value.get("thumbnail_url").is_none());
}

#[test]
fn a_recomputed_card_preview_keeps_the_stored_lines_by_language() {
    use flare_im_core_protocol::common::{
        AppCardContent, MessageContent, message_content::Content,
    };
    let envelope = serde_json::to_vec(&serde_json::json!({
        "pluginId": "example.poll", "contributionId": "example.poll.card",
        "schemaVersion": 1, "summary": "[Poll] Lunch?", "payload": {"pollId": "poll-1"}
    }))
    .unwrap();
    let mut card = IMMessage::try_from(ProtoMessage {
        server_id: "server-3".to_string(),
        content: Some(MessageContent {
            content: Some(Content::AppCard(AppCardContent {
                app_id: "example.poll".to_string(),
                card_type: "flare.plugin.message.v1".to_string(),
                summary: "[Poll] Lunch?".to_string(),
                payload: envelope,
                ..Default::default()
            })),
        }),
        ..Default::default()
    })
    .unwrap();
    let read = |message: &IMMessage| -> serde_json::Value {
        serde_json::from_str(&message.text_for_storage().unwrap()).unwrap()
    };
    let mut stored = read(&card);
    assert_eq!(stored["k"], "im.preview.custom");
    assert_eq!(stored["a"]["d"], "[Poll] Lunch?");
    assert!(stored["a"].get("pv").is_none());

    // The engine stored the card's lines by language: recomputing from content keeps them.
    stored["a"]["pv"] = serde_json::json!({"": "[投票] 午饭？", "en-US": "[Poll] Lunch?"});
    card.text_preview = stored.to_string();
    assert_eq!(read(&card)["a"]["pv"], stored["a"]["pv"]);

    // Lines stored for another card line, or a plain-text preview, are not carried over.
    let mut other = stored.clone();
    other["a"]["d"] = serde_json::json!("[Poll] Dinner?");
    card.text_preview = other.to_string();
    assert!(read(&card)["a"].get("pv").is_none());
    card.text_preview = "[Poll] Lunch?".to_string();
    assert!(read(&card)["a"].get("pv").is_none());
}
