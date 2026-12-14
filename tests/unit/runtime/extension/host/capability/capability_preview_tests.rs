use super::super::catalog_record::{CatalogRecord, CatalogRecords};
use super::*;
use crate::application::queries::ConversationViewAssembler;
use crate::domain::content::model::message_elem::CustomElem;
use crate::domain::content::policy::preview_storage::decode_or_user_text;
use crate::domain::{
    Conversation, ConversationReader, ConversationWriter, Elem, MessageReader, MessageWriter,
};
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};
use crate::infrastructure::persistence::{MemoryUserProfileStore, in_memory_empty_im_provider};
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

struct Inbox {
    api: CapabilityApi,
    bus: EventBus,
    user: Arc<RwLock<String>>,
    conversations: Arc<MemoryConversationStore>,
    messages: Arc<MemoryMessageStore>,
}

async fn inbox(warm: bool) -> Inbox {
    let backend = in_memory_empty_im_provider().extension_records.unwrap();
    if warm {
        CatalogRecords::new(backend.clone(), "app".into())
            .save(USER, &CatalogRecord::new(raw_catalog(), now_millis()))
            .await
            .unwrap();
    }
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
            // Offline catch-up can advance the summary before the nested snapshot.
            last_message: Some(
                crate::domain::content::model::message_elem::MessagePreviewElem {
                    message_id: "older".into(),
                    sender_id: "someone".into(),
                    r#type: Default::default(),
                    text: "earlier message".into(),
                    time: 0,
                },
            ),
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
    .with_card_previews(conversations.clone(), user.clone());
    api.load_catalog_projection(USER).await;
    Inbox {
        api,
        bus,
        user,
        conversations,
        messages,
    }
}

#[tokio::test]
async fn listing_an_unopened_card_uses_the_readers_local_catalog_without_writing() {
    let Inbox {
        api,
        user,
        conversations,
        messages,
        ..
    } = inbox(true).await;
    let views =
        ConversationViewAssembler::new(conversations, Arc::new(MemoryUserProfileStore::new()))
            .with_message_reader(messages.clone())
            .with_current_user(user.clone())
            .with_card_previews(Arc::new(api));
    let row = views.list(false).await.unwrap().pop().unwrap();
    let text = row.last_message_preview.unwrap();
    assert_eq!(row.last_message.unwrap().text, text);
    let lines = decode_or_user_text(&text).a.localized.unwrap();
    assert_eq!(lines[""], "[通话] 语音通话");
    assert_eq!(lines["en-US"], "[Call] Voice call");
    let fallback = card("server-1").text_preview;
    assert_eq!(
        messages
            .get("server-1")
            .await
            .unwrap()
            .unwrap()
            .text_preview,
        fallback
    );

    *user.write().await = "other-reader".into();
    let other = views.list(false).await.unwrap().pop().unwrap();
    assert_eq!(other.last_message_preview, Some(fallback));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_late_catalog_refreshes_the_last_card_without_opening_the_conversation() {
    use crate::extension::capability::CapabilityDispatchResult;
    use flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION;
    let Inbox {
        mut api,
        bus,
        messages,
        conversations,
        ..
    } = inbox(false).await;
    let mut events = bus.subscribe();
    assert_eq!(
        conversations
            .get("conversation-1")
            .await
            .unwrap()
            .unwrap()
            .last_message_preview,
        Some(card("server-1").text_preview)
    );
    api.dispatch_double = Some(Arc::new(|operation, payload| {
        assert_eq!(operation, UI_CATALOG_OPERATION);
        let data = super::super::catalog_fixture_response(raw_catalog(), &payload["digest"]);
        Box::pin(async move {
            Ok(CapabilityDispatchResult {
                success: true,
                data,
                request_id: "read".into(),
                plugin_id: "example.call".into(),
                capability_id: UI_CATALOG_OPERATION.into(),
                error: None,
            })
        })
    }));
    api.refresh_catalog_for_test().await;
    assert_eq!(next_update(&mut events).await, "conversation-1");
    let row = conversations.get("conversation-1").await.unwrap().unwrap();
    assert_eq!(row.last_message.unwrap().text, "earlier message");
    let text = row.last_message_preview.unwrap();
    assert_eq!(
        decode_or_user_text(&text).a.localized.unwrap()[""],
        "[通话] 语音通话"
    );
    assert_eq!(
        messages
            .get("server-1")
            .await
            .unwrap()
            .unwrap()
            .text_preview,
        text
    );
}

#[tokio::test]
async fn refresh_repairs_a_stale_summary_but_never_replaces_a_newer_message() {
    let Inbox {
        api,
        conversations,
        messages,
        ..
    } = inbox(true).await;
    let driver = api.card_previews.as_ref().unwrap();
    let fallback = card("server-1").text_preview;
    driver.refresh_inbox().await;
    let current = messages
        .get("server-1")
        .await
        .unwrap()
        .unwrap()
        .text_preview;
    assert_ne!(current, fallback);
    conversations
        .update_last_message(
            "conversation-1",
            "server-1",
            "sender",
            1,
            Some(&fallback),
            1,
        )
        .await
        .unwrap();
    driver.refresh_inbox().await;
    let repaired = conversations.get("conversation-1").await.unwrap().unwrap();
    assert_eq!(repaired.last_message_preview, Some(current));

    conversations
        .update_last_message("conversation-1", "server-2", "sender", 2, Some("newer"), 2)
        .await
        .unwrap();
    let declined = serde_json::from_value(
        json!({"entity": "c-1", "version": 2, "values": {"endReason": "declined"}}),
    )
    .unwrap();
    messages
        .apply_plugin_shared_state("server-1", &declined)
        .await
        .unwrap();
    driver
        .refresh_ids(&["server-1".into()], RefreshScope::Messages)
        .await;
    let newer = conversations.get("conversation-1").await.unwrap().unwrap();
    assert_eq!(newer.last_message_id.as_deref(), Some("server-2"));
    assert_eq!(newer.last_message_preview.as_deref(), Some("newer"));
}

#[tokio::test]
async fn a_card_preview_is_written_per_language_and_follows_the_shared_state() {
    let Inbox {
        api: _api,
        bus,
        messages,
        conversations,
        ..
    } = inbox(true).await;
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
