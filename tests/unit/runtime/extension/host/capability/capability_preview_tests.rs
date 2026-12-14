use super::super::catalog_record::{CatalogRecord, CatalogRecords};
use super::*;
use crate::application::commands::ConversationProjectionApplier;
use crate::application::queries::{ConversationViewAssembler, MessageViewAssembler};
use crate::domain::content::model::message_elem::{PLUGIN_MESSAGE_CARD_TYPE, QuoteElem, TextElem};
use crate::domain::content::policy::preview_storage::decode_or_user_text;
use crate::domain::{
    Conversation, ConversationReader, ConversationWriter, Elem, MessageKey, MessageReader,
    MessageSearchQuery, MessageStatus, MessageType, MessageWriter,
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
            "pluginId": "example.note", "version": "1.0.0", "manifestDigest": "digest",
            "grantRevision": 1, "operations": [],
            "extensions": {"platforms": ["web"], "contributions": [{
                "id": "example.note.card", "kind": "message-content", "schemaVersion": 1,
                "entityPath": "/noteId", "requiredPermissions": [],
                "schema": {
                    "title": "条目", "fields": [], "actions": [],
                    "blocks": [{"kind": "status", "path": "/result",
                        "hiddenWhen": [{"path": "/result", "exists": true, "negate": true}],
                        "values": {"saved": status("已保存")}}],
                    "translations": {"en-US": {"title": "Note", "fields": [], "actions": {},
                        "texts": {"更新内容": "Update", "已保存": "Saved"}}}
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
        "pluginId": "example.note", "contributionId": "example.note.card", "schemaVersion": 1,
        "summary": "更新内容", "displayName": "Flare Notes",
        "payload": {"noteId": "n-1"}
    });
    app_card(server_id, envelope)
}

fn app_card(server_id: &str, envelope: serde_json::Value) -> IMMessage {
    use flare_im_core_protocol::common::{
        AppCardContent, Message, MessageContent, message_content::Content,
    };

    IMMessage::try_from(Message {
        server_id: server_id.into(),
        client_msg_id: format!("client-{server_id}"),
        conversation_id: "conversation-1".into(),
        conversation_seq: 1,
        sender_id: "author".into(),
        message_type: MessageType::AppCard.into(),
        content: Some(MessageContent {
            content: Some(Content::AppCard(AppCardContent {
                app_id: envelope["pluginId"].as_str().unwrap().into(),
                card_type: PLUGIN_MESSAGE_CARD_TYPE.into(),
                payload: serde_json::to_vec(&envelope).unwrap(),
                ..Default::default()
            })),
        }),
        ..Default::default()
    })
    .unwrap()
}

struct Inbox {
    api: CapabilityApi,
    bus: EventBus,
    user: Arc<RwLock<String>>,
    conversations: Arc<MemoryConversationStore>,
    messages: Arc<MemoryMessageStore>,
}

impl Inbox {
    fn conversation_views(&self) -> ConversationViewAssembler {
        ConversationViewAssembler::new(
            self.conversations.clone(),
            Arc::new(MemoryUserProfileStore::new()),
        )
        .with_message_reader(self.messages.clone())
        .with_current_user(self.user.clone())
        .with_card_previews(Arc::new(self.api.clone()))
    }

    fn message_views(&self) -> MessageViewAssembler {
        MessageViewAssembler::new(
            self.messages.clone(),
            Arc::new(MemoryUserProfileStore::new()),
        )
        .with_member_names(self.conversations.clone())
        .with_card_previews(Arc::new(self.api.clone()), self.user.clone())
    }
}

async fn inbox(warm: bool) -> Inbox {
    inbox_with_catalog(warm.then(raw_catalog)).await
}

async fn inbox_with_catalog(catalog: Option<serde_json::Value>) -> Inbox {
    let backend = in_memory_empty_im_provider().extension_records.unwrap();
    if let Some(catalog) = catalog {
        CatalogRecords::new(backend.clone(), "app".into())
            .save(USER, &CatalogRecord::new(catalog, now_millis()))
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

fn mapped_catalog() -> serde_json::Value {
    let mut catalog = raw_catalog();
    let plugin = &mut catalog["plugins"][0];
    plugin["pluginId"] = json!("example.item");
    plugin["extensions"]["contributions"] = json!([{
        "id": "example.item.card", "kind": "message-content", "schemaVersion": 1,
        "entityPath": "/id", "requiredPermissions": [],
        "schema": {
            "title": "Item", "actions": [],
            "fields": [{"label":"Mode", "path":"/mode", "values":{"a":"First", "b":"Second"}}],
            "blocks": [{"kind":"status", "path":"/state",
                        "values":{"done":{"label":"Done", "tone":"neutral"}}}]
        }
    }]);
    catalog
}

fn stored_item(id: &str, seq: u64, summary: &str) -> IMMessage {
    let mut message = app_card(
        id,
        json!({
            "pluginId":"example.item", "contributionId":"example.item.card", "schemaVersion":1,
            "summary":summary, "displayName":"Items", "payload":{"id":id, "mode":"a"}
        }),
    );
    message.conversation_seq = seq;
    message
}

fn cache_line(item: &mut IMMessage, line: &str) {
    let mut payload = decode_or_user_text(&item.text_preview);
    payload.a.localized = Some([(String::new(), line.to_owned())].into());
    item.text_preview = serde_json::to_string(&payload).unwrap();
}

async fn store_updated_item(inbox: &Inbox, item: &IMMessage, version: u64, mode: &str) {
    inbox.messages.save_one(item).await.unwrap();
    let state = serde_json::from_value(json!({
        "entity":item.server_id, "version":version, "values":{"mode":mode, "state":"done"}
    }))
    .unwrap();
    let applied = inbox
        .messages
        .apply_plugin_shared_state(&item.server_id, &state)
        .await
        .unwrap();
    assert_eq!(applied, OperationApplyResult::Applied);
}

#[tokio::test]
async fn list_and_timeline_project_the_latest_card_without_rewriting_history() {
    let inbox = inbox_with_catalog(Some(mapped_catalog())).await;
    let earlier = stored_item("earlier", 53, "[First]");
    store_updated_item(&inbox, &earlier, 3, "a").await;
    let mut latest = stored_item("latest", 59, "[First]");
    latest.sender_id = USER.into();
    store_updated_item(&inbox, &latest, 4, "b").await;
    assert_eq!(earlier.text_preview, latest.text_preview);
    let mut stores = in_memory_empty_im_provider().store_ports();
    stores.conversations = inbox.conversations.clone();
    stores.messages = inbox.messages.clone();
    ConversationProjectionApplier::new(stores, inbox.bus.clone())
        .apply_synced_messages(&[latest.clone(), earlier], USER)
        .await
        .unwrap();
    let row = inbox
        .conversation_views()
        .list(false)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(row.last_message_id.as_deref(), Some("latest"));
    assert_eq!(row.max_seq, 59);
    assert_eq!(row.last_sender_id.as_deref(), Some(USER));
    let token = row.last_message_preview.unwrap();
    assert_eq!(
        decode_or_user_text(&token).a.localized.unwrap()[""],
        "[Item] Second · Done"
    );
    assert_eq!(row.last_message.unwrap().text, token);
    let page = inbox
        .message_views()
        .list("conversation-1", 0, 10)
        .await
        .unwrap();
    assert_eq!(page[0].text_preview, token);
    assert_eq!(
        decode_or_user_text(&page[1].text_preview)
            .a
            .localized
            .unwrap()[""],
        "[Item] First · Done"
    );
    let stored = inbox.messages.get("latest").await.unwrap().unwrap();
    assert_eq!(stored.text_preview, latest.text_preview);
    assert_eq!(stored.plugin_message().unwrap().summary, "[First]");
    let summary = inbox
        .conversations
        .get("conversation-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.last_message_id.as_deref(), Some("latest"));
    assert_eq!(summary.last_message_preview, Some(latest.text_preview));
}

#[tokio::test]
async fn a_cached_line_cannot_mask_newer_state_but_survives_an_unavailable_catalog() {
    let inbox = inbox_with_catalog(Some(mapped_catalog())).await;
    let mut item = stored_item("latest", 59, "First");
    cache_line(&mut item, "[Item] First · Done");
    store_updated_item(&inbox, &item, 4, "b").await;
    let views = inbox.message_views();
    let token = views.get("latest").await.unwrap().unwrap().text_preview;
    assert_eq!(
        decode_or_user_text(&token).a.localized.unwrap()[""],
        "[Item] Second · Done"
    );
    inbox.api.drop_catalog_projection();
    assert_eq!(
        views.get("latest").await.unwrap().unwrap().text_preview,
        item.text_preview
    );
}

#[tokio::test]
async fn a_cached_mapped_label_is_resolved_even_before_the_first_state_event() {
    let inbox = inbox_with_catalog(Some(mapped_catalog())).await;
    let mut item = stored_item("item", 2, "[First]");
    cache_line(&mut item, "[Item] [First]");
    inbox.messages.save_one(&item).await.unwrap();
    let view = inbox.message_views().get("item").await.unwrap().unwrap();
    let lines = decode_or_user_text(&view.text_preview).a.localized.unwrap();
    assert_eq!(lines[""], "[Item] First");
}

#[tokio::test]
async fn timeline_and_message_reads_fill_only_missing_card_lines_without_writing() {
    let inbox = inbox(true).await;
    let original = card("server-1");
    let stored = decode_or_user_text(&original.text_preview);
    assert_eq!(stored.k, keys::CUSTOM);
    assert_eq!(
        stored.a.description.as_deref(),
        Some("[Flare Notes] 更新内容")
    );
    assert!(stored.a.localized.is_none());
    let views = inbox.message_views();
    let expected = inbox
        .conversation_views()
        .get("conversation-1")
        .await
        .unwrap()
        .unwrap()
        .last_message_preview
        .unwrap();
    assert_eq!(
        decode_or_user_text(&expected).a.localized.unwrap()["en-US"],
        "[Note] Update"
    );
    let key = MessageKey {
        conversation_id: original.conversation_id.clone(),
        sender_id: original.sender_id.clone(),
        client_msg_id: original.client_msg_id.clone(),
    };
    for view in [
        views.list("conversation-1", 0, 10).await.unwrap().pop(),
        views.get("server-1").await.unwrap(),
        views.get_raw("server-1").await.unwrap(),
        views.get_by_key(&key).await.unwrap(),
        views
            .search_by_query(&MessageSearchQuery::text("flare.plugin", 5))
            .await
            .unwrap()
            .pop(),
    ] {
        assert_eq!(view.unwrap().text_preview, expected);
    }
    assert_eq!(
        inbox
            .messages
            .get("server-1")
            .await
            .unwrap()
            .unwrap()
            .text_preview,
        original.text_preview
    );
    *inbox.user.write().await = "other-reader".into();
    assert_eq!(
        views.get("server-1").await.unwrap().unwrap().text_preview,
        original.text_preview
    );
    *inbox.user.write().await = USER.into();
    let mut cached = stored;
    cached.a.localized = Some([("en-US".to_owned(), "Saved line".to_owned())].into());
    let token = serde_json::to_string(&cached).unwrap();
    inbox
        .messages
        .update_text_preview("server-1", &token)
        .await
        .unwrap();
    assert_eq!(
        views.get("server-1").await.unwrap().unwrap().text_preview,
        token
    );
}

fn quote(original: &IMMessage) -> IMMessage {
    let message = IMMessage {
        server_id: "reply".into(),
        conversation_id: original.conversation_id.clone(),
        conversation_seq: 2,
        message_type: MessageType::Quote,
        content: Some(Elem::Quote(QuoteElem {
            quoted_message_id: original.server_id.clone(),
            quoted_sender_id: original.sender_id.clone(),
            quoted_text_preview: "Sender line".into(),
            quoted_content: original.content.clone().map(Box::new),
            current_content: Some(Box::new(Elem::Text(TextElem {
                text: "Reply".into(),
                mentions: Vec::new(),
            }))),
        })),
        ..Default::default()
    };
    IMMessage::try_from(message.to_proto()).unwrap()
}

#[tokio::test]
async fn card_quote_uses_the_visible_local_original_even_outside_the_page() {
    let inbox = inbox(true).await;
    let views = inbox.message_views();
    let reply = quote(&card("server-1"));
    assert_eq!(reply.quote_preview.as_deref(), Some("Sender line"));
    inbox.messages.save_one(&reply).await.unwrap();
    let page = views.list("conversation-1", 0, 10).await.unwrap();
    let expected = &page[1].text_preview;
    assert_eq!(
        decode_or_user_text(expected).a.localized.unwrap()["en-US"],
        "[Note] Update"
    );
    assert_eq!(page[0].quote_preview.as_ref(), Some(expected));
    let view = views.get("reply").await.unwrap().unwrap();
    assert_eq!(view.quote_preview.as_ref(), Some(expected));
    assert_eq!(view.to_proto(), reply.to_proto());
    assert_eq!(
        inbox
            .messages
            .get("reply")
            .await
            .unwrap()
            .unwrap()
            .quote_preview,
        reply.quote_preview
    );

    let mut conversation = inbox
        .conversations
        .get("conversation-1")
        .await
        .unwrap()
        .unwrap();
    conversation.visible_after_seq = 1;
    inbox.conversations.save_one(&conversation).await.unwrap();
    assert_eq!(
        views.get("reply").await.unwrap().unwrap().quote_preview,
        reply.quote_preview
    );
}

#[tokio::test]
async fn card_quote_retains_sender_line_for_unavailable_or_unrelated_originals() {
    let inbox = inbox(true).await;
    let views = inbox.message_views();
    let reply = quote(&card("server-1"));
    inbox.messages.save_one(&reply).await.unwrap();
    for original in [
        IMMessage {
            conversation_id: "other".into(),
            ..card("server-1")
        },
        IMMessage {
            sender_id: "other".into(),
            ..card("server-1")
        },
        IMMessage {
            status: MessageStatus::Recalled,
            ..card("server-1")
        },
        IMMessage {
            status: MessageStatus::Deleted,
            ..card("server-1")
        },
    ] {
        inbox.messages.save_one(&original).await.unwrap();
        assert_eq!(
            views.get("reply").await.unwrap().unwrap().quote_preview,
            reply.quote_preview
        );
    }
    inbox.messages.delete("server-1").await.unwrap();
    assert_eq!(
        views.get("reply").await.unwrap().unwrap().quote_preview,
        reply.quote_preview
    );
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
    assert_eq!(lines[""], "[条目] 更新内容");
    assert_eq!(lines["en-US"], "[Note] Update");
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
                plugin_id: "example.note".into(),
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
        "[条目] 更新内容"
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
    let saved = serde_json::from_value(
        json!({"entity": "n-1", "version": 2, "values": {"result": "saved"}}),
    )
    .unwrap();
    messages
        .apply_plugin_shared_state("server-1", &saved)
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
    assert_eq!(lines[""], "[条目] 更新内容");
    assert_eq!(lines["en-US"], "[Note] Update");
    let conversation = conversations.get("conversation-1").await.unwrap().unwrap();
    let preview = decode_or_user_text(conversation.last_message_preview.as_deref().unwrap());
    assert_eq!(
        preview.a.description.as_deref(),
        Some("[Flare Notes] 更新内容")
    );
    assert_eq!(preview.a.localized.unwrap()["en-US"], "[Note] Update");

    let saved: flare_im_plugin_sdk_protocol::state::SharedState = serde_json::from_value(
        json!({"entity": "n-1", "version": 2, "values": {"result": "saved"}}),
    )
    .unwrap();
    messages
        .apply_plugin_shared_state("server-1", &saved)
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
        "[Note] Update · Saved"
    );
}
