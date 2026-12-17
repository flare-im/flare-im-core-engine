use super::{ReplayMode, SyncEventApplier};
use crate::application::commands::{EventClaim, EventDeduper};
use crate::domain::{
    ConversationReader, ConversationWriter, MessageReader, MessageWriter, SyncCursorReader,
    SyncCursorVo, SyncCursorWriter,
};
use crate::error::Result;
use crate::events::EventBus;
use crate::extension::storage::StoreProvider;
use crate::infrastructure::persistence::{SqliteMessageRepo, sqlite_init_schema};
use async_trait::async_trait;
use sqlx::SqlitePool;
use std::sync::Arc;

struct NoopConversationStore;
struct NoopSyncCursorStore;

#[async_trait]
impl ConversationReader for NoopConversationStore {
    async fn get(&self, _conversation_id: &str) -> Result<Option<crate::domain::Conversation>> {
        Ok(None)
    }

    async fn list(&self) -> Result<Vec<crate::domain::Conversation>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl ConversationWriter for NoopConversationStore {
    async fn commit_message_projection(
        &self,
        _expected: &crate::domain::Conversation,
        _projected: &crate::domain::Conversation,
    ) -> Result<bool> {
        Ok(true)
    }

    async fn save_batch(&self, _conversations: &[crate::domain::Conversation]) -> Result<()> {
        Ok(())
    }
    async fn save_one(&self, _conversation: &crate::domain::Conversation) -> Result<()> {
        Ok(())
    }
    async fn update_unread(
        &self,
        _conversation_id: &str,
        _unread_count: u32,
        _last_read_seq: u64,
    ) -> Result<()> {
        Ok(())
    }
    async fn set_pinned(&self, _conversation_id: &str, _pinned: bool) -> Result<()> {
        Ok(())
    }
    async fn set_muted(&self, _conversation_id: &str, _muted: bool) -> Result<()> {
        Ok(())
    }
    async fn set_notify_all(&self, _conversation_id: &str, _enabled: bool) -> Result<()> {
        Ok(())
    }
    async fn set_archived(&self, _conversation_id: &str, _archived: bool) -> Result<()> {
        Ok(())
    }

    async fn mark_unread(&self, _conversation_id: &str) -> Result<u32> {
        Ok(1)
    }
    async fn update_draft(&self, _conversation_id: &str, _draft: Option<&str>) -> Result<()> {
        Ok(())
    }
    async fn delete(&self, _conversation_id: &str) -> Result<()> {
        Ok(())
    }
    async fn merge_conversation_identity(
        &self,
        _from_conversation_id: &str,
        _to_conversation_id: &str,
    ) -> Result<()> {
        Ok(())
    }
    async fn clear_local_chat_history(
        &self,
        _conversation_id: &str,
        _cleared_through_seq: u64,
    ) -> Result<()> {
        Ok(())
    }
    async fn update_last_message(
        &self,
        _conversation_id: &str,
        _last_message_id: &str,
        _last_sender_id: &str,
        _last_message_at: u64,
        _last_message_preview: Option<&str>,
        _max_seq: u64,
    ) -> Result<()> {
        Ok(())
    }
    async fn recompute_unread_for_user(
        &self,
        _conversation_id: &str,
        _current_user_id: &str,
    ) -> Result<()> {
        Ok(())
    }
}

#[async_trait]
impl SyncCursorReader for NoopSyncCursorStore {
    async fn get_conversation_cursor(
        &self,
        _user_id: &str,
        _conversation_id: &str,
    ) -> Result<Option<SyncCursorVo>> {
        Ok(None)
    }

    async fn get_raw(&self, _key: &str) -> Result<Option<String>> {
        Ok(None)
    }
}

#[async_trait]
impl SyncCursorWriter for NoopSyncCursorStore {
    async fn save_conversation_cursor(&self, _cursor: &SyncCursorVo) -> Result<()> {
        Ok(())
    }

    async fn save_raw(&self, _key: &str, _cursor: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn an_in_flight_recall_stays_outside_the_sync_cursor_and_can_retry_after_failure() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let message_repo = Arc::new(SqliteMessageRepo::new(pool));
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: message_repo.clone(),
        conversations: Arc::new(NoopConversationStore),
        conversation_participants: None,
        cursors: Arc::new(NoopSyncCursorStore),
        timeline_coverage: Arc::new(
            crate::infrastructure::persistence::MemoryTimelineCoverageStore::new(),
        ),
        outgoing: None,
        pending_send_reader: None,
        pending_send_writer: None,
        upload_manifest_store: None,
        media_cache_store: None,
        media_cache_invalidation: None,
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: None,
        user_profiles_writer: None,
        extension_records: None,
    };
    let deduper = EventDeduper::new(Some(32));
    let applier = SyncEventApplier::new(
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        EventBus::new(),
        deduper.clone(),
    );
    let event = flare_im_core_protocol::common::Event {
        event_id: "recall-in-flight".into(),
        conversation_id: "conv-1".into(),
        conversation_seq: 2,
        payload: Some(flare_im_core_protocol::common::event::Payload::Recall(
            flare_im_core_protocol::common::MessageRecallEvent {
                server_msg_id: "server-1".into(),
                ..Default::default()
            },
        )),
        ..Default::default()
    };
    let EventClaim::New(owner) = deduper.claim(&event) else {
        panic!("live owner")
    };
    assert_eq!(
        applier
            .apply_events(
                "u1",
                std::slice::from_ref(&event),
                ReplayMode::CriticalEvents
            )
            .await,
        [false]
    );
    drop(owner);
    // The first attempt failed because the message was missing.
    assert_eq!(
        applier
            .apply_events(
                "u1",
                std::slice::from_ref(&event),
                ReplayMode::CriticalEvents
            )
            .await,
        [false]
    );
    let message = crate::domain::IMMessage::try_from(flare_im_core_protocol::common::Message {
        server_id: "server-1".into(),
        client_msg_id: "client-1".into(),
        conversation_id: "conv-1".into(),
        conversation_seq: 1,
        ..Default::default()
    })
    .unwrap();
    message_repo.save_one(&message).await.unwrap();
    assert_eq!(
        applier
            .apply_events(
                "u1",
                std::slice::from_ref(&event),
                ReplayMode::CriticalEvents
            )
            .await,
        [true]
    );
    assert_eq!(
        message_repo.get("server-1").await.unwrap().unwrap().status,
        flare_im_core_protocol::common::MessageStatus::Recalled
    );
    assert_eq!(
        applier
            .apply_events("u1", &[event], ReplayMode::CriticalEvents)
            .await,
        [true]
    );
}

#[tokio::test]
async fn replay_read_receipt_marks_outgoing_messages_as_read() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let message_repo = Arc::new(SqliteMessageRepo::new(pool));
    let bus = EventBus::new();
    let applier = SyncEventApplier::new(
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        StoreProvider {
            plugin_commands: None,
            plugin_consents: None,
            plugin_bundle_storage: None,
            messages: message_repo.clone(),
            conversations: Arc::new(NoopConversationStore),
            conversation_participants: None,
            cursors: Arc::new(NoopSyncCursorStore),
            timeline_coverage: Arc::new(
                crate::infrastructure::persistence::MemoryTimelineCoverageStore::new(),
            ),
            outgoing: None,
            pending_send_reader: None,
            pending_send_writer: None,
            upload_manifest_store: None,
            media_cache_store: None,
            media_cache_invalidation: None,
            media_cache_admin: None,
            user_file_download_store: None,
            user_profiles_reader: None,
            user_profiles_writer: None,
            extension_records: None,
        }
        .store_ports(),
        bus,
        EventDeduper::new(Some(32)),
    );

    let message = crate::domain::IMMessage {
        server_id: "server-outgoing-1".to_string(),
        client_msg_id: "client-outgoing-1".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        conversation_seq: 5,
        status: flare_im_core_protocol::common::MessageStatus::Sent,
        ..Default::default()
    };
    message_repo.save_batch(&[message]).await.unwrap();

    let event = flare_im_core_protocol::common::Event {
        conversation_id: "conv-1".to_string(),
        payload: Some(flare_im_core_protocol::common::event::Payload::Read(
            flare_im_core_protocol::common::ReadReceiptEvent {
                conversation_id: "conv-1".to_string(),
                read_seq: 5,
                user_id: "u2".to_string(),
                ..Default::default()
            },
        )),
        ..Default::default()
    };

    applier
        .apply_events("u1", &[event], ReplayMode::CriticalEvents)
        .await;

    let updated = message_repo
        .get("server-outgoing-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        updated.status,
        flare_im_core_protocol::common::MessageStatus::Sent
    );
    assert!(updated.is_read);
}

#[tokio::test]
async fn replay_edits_never_make_or_unmake_a_plugin_card() {
    use flare_im_core_protocol::common::message_content::Content;
    use flare_im_core_protocol::common::{
        AppCardContent, MessageContent, MessageEditEvent, TextContent, event::Payload,
    };
    use prost::Message as _;
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let message_repo = Arc::new(SqliteMessageRepo::new(pool));
    let applier = SyncEventApplier::new(
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        StoreProvider {
            plugin_commands: None,
            plugin_consents: None,
            plugin_bundle_storage: None,
            messages: message_repo.clone(),
            conversations: Arc::new(NoopConversationStore),
            conversation_participants: None,
            cursors: Arc::new(NoopSyncCursorStore),
            timeline_coverage: Arc::new(
                crate::infrastructure::persistence::MemoryTimelineCoverageStore::new(),
            ),
            outgoing: None,
            pending_send_reader: None,
            pending_send_writer: None,
            upload_manifest_store: None,
            media_cache_store: None,
            media_cache_invalidation: None,
            media_cache_admin: None,
            user_file_download_store: None,
            user_profiles_reader: None,
            user_profiles_writer: None,
            extension_records: None,
        }
        .store_ports(),
        EventBus::new(),
        EventDeduper::new(Some(32)),
    );
    let text = |text: &str| MessageContent {
        content: Some(Content::Text(TextContent {
            text: text.into(),
            ..Default::default()
        })),
    };
    let card = MessageContent {
            content: Some(Content::AppCard(AppCardContent {
                card_type: crate::domain::content::model::message_elem::PLUGIN_MESSAGE_CARD_TYPE.into(),
                payload: br#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"Poll","payload":{"pollId":"p1"}}"#.to_vec(),
                ..Default::default()
            })),
        };
    let stored = |server_id: &str, seq: u64, content: &MessageContent| {
        let mut message =
            crate::domain::IMMessage::try_from(flare_im_core_protocol::common::Message {
                server_id: server_id.into(),
                client_msg_id: format!("c-{server_id}"),
                conversation_id: "conv-1".into(),
                sender_id: "u2".into(),
                conversation_seq: seq,
                content: Some(content.clone()),
                ..Default::default()
            })
            .unwrap();
        message.encoded_content = content.encode_to_vec();
        message
    };
    message_repo
        .save_batch(&[
            stored("s-text", 1, &text("hello")),
            stored("s-card", 2, &card),
            stored("s-other", 3, &text("plain")),
        ])
        .await
        .unwrap();
    let edit = |server_msg_id: &str, seq: u64, content: MessageContent| {
        flare_im_core_protocol::common::Event {
            conversation_id: "conv-1".into(),
            conversation_seq: seq,
            payload: Some(Payload::Edit(MessageEditEvent {
                server_msg_id: server_msg_id.into(),
                new_content: Some(content),
                ..Default::default()
            })),
            ..Default::default()
        }
    };
    let outcomes = applier
        .apply_events(
            "u1",
            &[
                edit("s-text", 10, card.clone()),
                edit("s-card", 11, text("gone")),
                edit("s-other", 12, text("edited")),
            ],
            ReplayMode::CriticalEvents,
        )
        .await;
    assert_eq!(outcomes, vec![true, true, true], "consumed, never replayed");
    let content_of = |message: crate::domain::IMMessage| {
        MessageContent::decode(message.encoded_content.as_slice()).unwrap()
    };
    let text_now = message_repo.get("s-text").await.unwrap().unwrap();
    assert!(!text_now.is_top_level_plugin_card(), "no card appears");
    assert_eq!(content_of(text_now), text("hello"));
    let card_now = message_repo.get("s-card").await.unwrap().unwrap();
    assert!(card_now.is_top_level_plugin_card(), "the card stays");
    assert_eq!(content_of(card_now), card);
    let other = message_repo.get("s-other").await.unwrap().unwrap();
    assert_eq!(content_of(other), text("edited"), "plain edits apply");
}

#[tokio::test]
async fn replay_plugin_state_waits_for_its_card_then_applies_newer_versions_only() {
    use crate::events::{MessageEvent, SdkEvent};
    use flare_im_core_protocol::common::event::Payload;
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let message_repo = Arc::new(SqliteMessageRepo::new(pool));
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let applier = SyncEventApplier::new(
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        StoreProvider {
            plugin_commands: None,
            plugin_consents: None,
            plugin_bundle_storage: None,
            messages: message_repo.clone(),
            conversations: Arc::new(NoopConversationStore),
            conversation_participants: None,
            cursors: Arc::new(NoopSyncCursorStore),
            timeline_coverage: Arc::new(
                crate::infrastructure::persistence::MemoryTimelineCoverageStore::new(),
            ),
            outgoing: None,
            pending_send_reader: None,
            pending_send_writer: None,
            upload_manifest_store: None,
            media_cache_store: None,
            media_cache_invalidation: None,
            media_cache_admin: None,
            user_file_download_store: None,
            user_profiles_reader: None,
            user_profiles_writer: None,
            extension_records: None,
        }
        .store_ports(),
        bus,
        EventDeduper::new(Some(32)),
    );
    let event =
        |id: &str, seq: u64, version: u64, values: &str| flare_im_core_protocol::common::Event {
            event_id: id.to_string(),
            conversation_id: "conv-1".to_string(),
            conversation_seq: seq,
            r#type: flare_im_core_protocol::common::EventType::EventMessagePluginState as i32,
            payload: Some(Payload::PluginState(
                flare_im_core_protocol::common::PluginStateEvent {
                    server_msg_id: "server-card-1".to_string(),
                    plugin_id: "example.poll".to_string(),
                    entity: "poll-1".to_string(),
                    version,
                    values_json: values.to_string(),
                },
            )),
            ..Default::default()
        };
    let newer = event("e-2", 9, 2, r#"{"counts":[1,0]}"#);
    assert_eq!(
        applier
            .apply_events(
                "u1",
                std::slice::from_ref(&newer),
                ReplayMode::CriticalEvents
            )
            .await,
        [false],
        "the card is not stored yet: the event stays outside the cursor"
    );

    let envelope = serde_json::json!({
        "pluginId": "example.poll", "contributionId": "example.poll.card", "schemaVersion": 1,
        "summary": "Poll", "payload": {"pollId": "poll-1"}
    });
    let mut card = crate::domain::IMMessage {
        server_id: "server-card-1".to_string(),
        client_msg_id: "client-card-1".to_string(),
        conversation_id: "conv-1".to_string(),
        conversation_seq: 8,
        content: Some(crate::domain::Elem::Custom(
            crate::domain::content::model::message_elem::CustomElem {
                r#type: "flare.plugin.message.v1".into(),
                payload: serde_json::to_vec(&envelope).unwrap(),
                description: String::new(),
                metadata: Default::default(),
            },
        )),
        ..Default::default()
    };
    card.materialize_encoded_content_from_elem();
    message_repo.save_batch(&[card]).await.unwrap();
    let older = event("e-1", 7, 1, r#"{"counts":[0,0]}"#);
    assert_eq!(
        applier
            .apply_events("u1", &[newer, older], ReplayMode::CriticalEvents)
            .await,
        [true, true]
    );
    let mut announced = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SdkEvent::Message(MessageEvent::PluginStateChanged { version, .. }) = event {
            announced.push(version);
        }
    }
    assert_eq!(announced, [2], "only the newer version is announced");
    let stored = message_repo.get("server-card-1").await.unwrap().unwrap();
    let shared = stored.plugin_shared_state(None).unwrap();
    assert_eq!(shared.version, 2);
    assert_eq!(shared.values["counts"], serde_json::json!([1, 0]));
}

/// Revocation reaches the media cache through sync: once a message is recalled or deleted its
/// pictures leave this device, and other cached files stay.
#[tokio::test]
async fn a_recalled_or_deleted_message_leaves_the_media_cache() {
    use crate::domain::MediaCacheStore;
    use flare_im_core_protocol::common::message_content::Content;
    use flare_im_core_protocol::common::{
        ForwardContent, ForwardItem, ImageContent, ImageGroupContent, ImageGroupThumbnail,
        ImageInfo, MessageContent, MessageDeleteEvent, MessageRecallEvent, event::Payload,
    };
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let root = std::env::temp_dir().join(format!("flare-revoke-{}", uuid::Uuid::new_v4().simple()));
    let cache = Arc::new(
        crate::infrastructure::persistence::sqlite::SqliteMediaCacheRepo::create(
            pool.clone(),
            root.clone(),
        )
        .await
        .unwrap(),
    );
    let message_repo = Arc::new(SqliteMessageRepo::new(pool));
    let applier = SyncEventApplier::new(
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        StoreProvider {
            plugin_commands: None,
            plugin_consents: None,
            plugin_bundle_storage: None,
            messages: message_repo.clone(),
            conversations: Arc::new(NoopConversationStore),
            conversation_participants: None,
            cursors: Arc::new(NoopSyncCursorStore),
            timeline_coverage: Arc::new(
                crate::infrastructure::persistence::MemoryTimelineCoverageStore::new(),
            ),
            outgoing: None,
            pending_send_reader: None,
            pending_send_writer: None,
            upload_manifest_store: None,
            media_cache_store: Some(cache.clone()),
            media_cache_invalidation: Some(cache.clone()),
            media_cache_admin: None,
            user_file_download_store: None,
            user_profiles_reader: None,
            user_profiles_writer: None,
            extension_records: None,
        }
        .store_ports(),
        EventBus::new(),
        EventDeduper::new(Some(32)),
    );
    for (seq, file_id) in [(1, "pic-recalled"), (2, "pic-deleted"), (3, "pic-private")] {
        let info = |id: &str| ImageInfo {
            image_id: id.into(),
            ..Default::default()
        };
        let source = info(file_id);
        let thumbnail = info(&format!("{file_id}-thumb"));
        let content = if seq == 2 {
            Content::Forward(ForwardContent {
                items: vec![ForwardItem {
                    content: Some(MessageContent {
                        content: Some(Content::ImageGroup(ImageGroupContent {
                            images: vec![source],
                            thumbnails: vec![ImageGroupThumbnail {
                                image_index: 0,
                                thumbnail: Some(thumbnail),
                            }],
                            ..Default::default()
                        })),
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            })
        } else {
            Content::Image(ImageContent {
                source: Some(source),
                thumbnail: Some(thumbnail),
                ..Default::default()
            })
        };
        let message = crate::domain::IMMessage::try_from(flare_im_core_protocol::common::Message {
            server_id: format!("server-{seq}"),
            client_msg_id: format!("client-{seq}"),
            conversation_id: "conv-1".into(),
            conversation_seq: seq,
            content: Some(MessageContent {
                content: Some(content),
            }),
            ..Default::default()
        })
        .unwrap();
        message_repo.save_one(&message).await.unwrap();
        for id in [file_id.to_string(), format!("{file_id}-thumb")] {
            cache.put_bytes(&id, b"png", "image/png").await.unwrap();
        }
    }
    cache
        .put_bytes("pic-kept", b"png", "image/png")
        .await
        .unwrap();
    let events = [
        Payload::Recall(MessageRecallEvent {
            server_msg_id: "server-1".into(),
            ..Default::default()
        }),
        Payload::Delete(MessageDeleteEvent {
            server_msg_id: "server-2".into(),
            scope: Some(2),
            ..Default::default()
        }),
        Payload::Delete(MessageDeleteEvent {
            server_msg_id: "server-3".into(),
            scope: Some(1),
            target_user_id: Some("u1".into()),
            ..Default::default()
        }),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, payload)| flare_im_core_protocol::common::Event {
        event_id: format!("revoke-{i}"),
        conversation_id: "conv-1".into(),
        conversation_seq: 3 + i as u64,
        payload: Some(payload),
        ..Default::default()
    })
    .collect::<Vec<_>>();
    assert_eq!(
        applier
            .apply_events("u1", &events, ReplayMode::CriticalEvents)
            .await,
        [true, true, true]
    );
    for gone in [
        "pic-recalled",
        "pic-recalled-thumb",
        "pic-deleted",
        "pic-deleted-thumb",
    ] {
        assert!(
            cache.get_cached(gone).await.unwrap().is_none(),
            "{gone} still cached"
        );
    }
    assert!(cache.get_cached("pic-kept").await.unwrap().is_some());
    assert!(cache.get_cached("pic-private").await.unwrap().is_some());
    assert!(
        cache
            .get_cached("pic-private-thumb")
            .await
            .unwrap()
            .is_some()
    );
    let _ = std::fs::remove_dir_all(root);
}
