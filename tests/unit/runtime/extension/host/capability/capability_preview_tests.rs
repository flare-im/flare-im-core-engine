use super::super::catalog_record::{CatalogRecord, CatalogRecords};
use super::*;
use crate::domain::content::model::message_elem::CustomElem;
use crate::domain::content::policy::preview_storage::decode_or_user_text;
use crate::domain::{
    Conversation, ConversationReader, ConversationWriter, Elem, MessageReader, MessageWriter,
};
use crate::infrastructure::persistence::in_memory_empty_im_provider;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};
use crate::infrastructure::transport::http::http_client::HttpRequestContext;
use crate::runtime::executor::now_millis;
use serde_json::json;
use std::time::Duration;

const USER: &str = "reader";

fn raw_catalog() -> serde_json::Value {
    let status = |label: &str| json!({"label": label, "tone": "neutral"});
    json!({
        "appId": "app", "version": 1, "validUntilMs": 1,
        "plugins": [{
            "pluginId": "example.call", "version": "1.0.0", "manifestDigest": "digest",
            "grantRevision": 1, "operations": [],
            "extensions": {"platforms": ["web"], "contributions": [{
                "id": "example.call.card", "kind": "message-content", "schemaVersion": 1,
                "entityPath": "/callId", "requiredPermissions": [],
                "schema": {
                    "title": "通话", "fields": [], "actions": [],
                    "blocks": [{"kind": "status", "path": "/endReason",
                        "hiddenWhen": [{"path": "/endReason", "exists": true, "negate": true}],
                        "values": {"declined": status("已拒绝")}}],
                    "translations": {"en-US": {"title": "Call", "fields": [], "actions": {},
                        "texts": {"语音通话": "Voice call", "已拒绝": "Declined"}}}
                }
            }]}
        }]
    })
}

async fn next_update(events: &mut crate::events::EventReceiver) -> String {
    let update = async {
        loop {
            if let Ok(SdkEvent::Conversation(ConversationEvent::Updated { conversation_id })) =
                events.recv().await
            {
                return conversation_id;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), update)
        .await
        .expect("conversation update")
}

fn card(server_id: &str) -> IMMessage {
    let envelope = json!({
        "pluginId": "example.call", "contributionId": "example.call.card", "schemaVersion": 1,
        "summary": "语音通话", "displayName": "Flare Calls",
        "payload": {"callId": "c-1"}
    });
    IMMessage {
        server_id: server_id.into(),
        conversation_id: "conversation-1".into(),
        content: Some(Elem::Custom(CustomElem {
            r#type: "flare.plugin.message.v1".into(),
            payload: serde_json::to_vec(&envelope).unwrap(),
            description: String::new(),
            metadata: Default::default(),
        })),
        text_preview: r#"{"k":"im.preview.custom","a":{"d":"[Flare Calls] 语音通话"}}"#.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_card_preview_is_written_per_language_and_follows_the_shared_state() {
    let backend = in_memory_empty_im_provider().extension_records.unwrap();
    CatalogRecords::new(backend.clone(), "app".into())
        .save(USER, &CatalogRecord::new(raw_catalog(), now_millis()))
        .await
        .unwrap();
    let user = Arc::new(RwLock::new(USER.to_owned()));
    let bus = EventBus::new();
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());
    messages.save_one(&card("server-1")).await.unwrap();
    conversations
        .save_one(&Conversation {
            conversation_id: "conversation-1".into(),
            last_message_id: Some("server-1".into()),
            last_message_preview: Some(card("server-1").text_preview),
            ..Default::default()
        })
        .await
        .unwrap();
    let api = CapabilityApi::new(
        "http://127.0.0.1:1",
        user.clone(),
        "app",
        Arc::new(HttpRequestContext::new()),
    )
    .with_catalog_records(Some(backend))
    .with_plugin_host_profile(json!({
        "platform": "web",
        "kitVocabulary": flare_im_plugin_sdk_protocol::ui::engine_vocabulary(),
    }))
    .unwrap()
    .with_message_state(messages.clone(), bus.clone())
    .with_card_previews(conversations.clone(), user);
    api.load_catalog_projection(USER).await;
    let mut events = bus.subscribe();
    let localized = async |id: &str| {
        let stored = messages.get(id).await.unwrap().unwrap();
        decode_or_user_text(&stored.text_preview)
            .a
            .localized
            .unwrap_or_default()
    };

    bus.publish(SdkEvent::Message(MessageEvent::Received {
        message: Box::new(card("server-1")),
    }));
    assert_eq!(next_update(&mut events).await, "conversation-1");
    let lines = localized("server-1").await;
    assert_eq!(lines[""], "[通话] 语音通话");
    assert_eq!(lines["en-US"], "[Call] Voice call");
    let conversation = conversations.get("conversation-1").await.unwrap().unwrap();
    let preview = decode_or_user_text(conversation.last_message_preview.as_deref().unwrap());
    assert_eq!(
        preview.a.description.as_deref(),
        Some("[Flare Calls] 语音通话")
    );
    assert_eq!(preview.a.localized.unwrap()["en-US"], "[Call] Voice call");

    let declined: flare_im_plugin_sdk_protocol::state::SharedState = serde_json::from_value(
        json!({"entity": "c-1", "version": 2, "values": {"endReason": "declined"}}),
    )
    .unwrap();
    messages
        .apply_plugin_shared_state("server-1", &declined)
        .await
        .unwrap();
    bus.publish(SdkEvent::Message(MessageEvent::PluginStateChanged {
        conversation_id: "conversation-1".into(),
        message_id: "server-1".into(),
        version: 2,
    }));
    next_update(&mut events).await;
    assert_eq!(
        localized("server-1").await["en-US"],
        "[Call] Voice call · Declined"
    );
}
