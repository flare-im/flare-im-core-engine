use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use super::*;
use crate::domain::{Conversation, apply_remote_settings_version, user_settings_version};
use crate::domain::{ConversationReader, ConversationWriter};
use crate::infrastructure::persistence::memory_im::MemoryConversationStore;

#[derive(Default)]
struct FakeSessionSyncRunner {
    fail_read_ack: bool,
    settings: Mutex<Vec<(String, u64, ConversationUserSettingsPatch)>>,
    /// Holds each settings push until a permit is added.
    gate: Option<tokio::sync::Semaphore>,
    /// Answers a settings push the way the server does: writes its draft back and marks the row clean.
    server: Option<Arc<MemoryConversationStore>>,
    /// Another device's older draft: the push answers with it, then reports the push as failed.
    answer_older_then_fail: Option<&'static str>,
}

impl ConversationSettingsSync for FakeSessionSyncRunner {
    fn push_conversation_user_settings<'a>(
        &'a self,
        conversation_id: &'a str,
        base_settings_version: u64,
        patch: ConversationUserSettingsPatch,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            let draft = patch.draft.clone();
            self.settings.lock().await.push((
                conversation_id.to_owned(),
                base_settings_version,
                patch,
            ));
            if let Some(gate) = &self.gate {
                gate.acquire().await.expect("gate").forget();
            }
            let Some(server) = &self.server else {
                return Ok(());
            };
            let mut row = server.get(conversation_id).await?.expect("conversation");
            row.draft = self
                .answer_older_then_fail
                .map(str::to_owned)
                .or(draft)
                .filter(|draft| !draft.is_empty());
            apply_remote_settings_version(&mut row, base_settings_version + 1);
            server.save_batch(&[row]).await?;
            match self.answer_older_then_fail {
                Some(_) => Err(CoreSdkError::localized(
                    ErrorCode::NetworkConnectionLost,
                    "settings push lost",
                )),
                None => Ok(()),
            }
        })
    }

    fn ensure_conversation<'a>(
        &'a self,
        _conversation_id: &'a str,
        _conversation_type: crate::domain::conversation::model::ConversationType,
        _channel_id: &'a str,
        _member_ids: Vec<String>,
    ) -> Pin<Box<dyn Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(async { panic!("history clear cannot establish a conversation") })
    }
}

impl SessionSyncRunner for FakeSessionSyncRunner {
    fn request_message_sync(
        &self,
        _conversation_id: &str,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }

    fn request_message_sync_from_seq(
        &self,
        _conversation_id: &str,
        _last_seq: u64,
        _limit: i32,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }

    fn send_read_ack(
        &self,
        _conversation_id: &str,
        _read_seq: u64,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move {
            if self.fail_read_ack {
                Err(CoreSdkError::localized(
                    ErrorCode::NetworkConnectionLost,
                    "read ack failed",
                ))
            } else {
                Ok(())
            }
        })
    }

    fn request_participants_sync(
        &self,
        _conversation_id: &str,
        _limit: i32,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<ConversationParticipant>>> + Send + '_>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

fn command_use_case(
    store: Arc<MemoryConversationStore>,
    read_ack_sync: Arc<dyn SessionSyncRunner>,
) -> ConversationCommandUseCase {
    ConversationCommandUseCase {
        clock: &crate::runtime::executor::PlatformClock,
        store: store.clone(),
        messages: None,
        cursors: None,
        timeline_coverage: None,
        current_user_id: Arc::new(RwLock::new("hugo".to_string())),
        identity_service: ConversationIdentityService,
        read_service: ConversationReadService,
        settings_sync: None,
        read_ack_sync: Some(read_ack_sync),
        drafts: super::super::draft_push::DraftPushes::new(
            &crate::runtime::executor::PlatformTasks,
            store,
            None,
        ),
    }
}

/// A use case that pushes drafts through `sync`.
fn drafting_use_case(
    store: Arc<MemoryConversationStore>,
    sync: Arc<FakeSessionSyncRunner>,
) -> ConversationCommandUseCase {
    let mut use_case = command_use_case(Arc::clone(&store), sync.clone());
    use_case.settings_sync = Some(sync.clone());
    use_case.drafts = super::super::draft_push::DraftPushes::new(
        &crate::runtime::executor::PlatformTasks,
        store,
        Some(sync),
    );
    use_case
}

async fn eventually(mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..400 {
        if done().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("condition not reached");
}

/// Draft saves come in on every pause in typing and right before every send. Waiting for the
/// server inside the call held the browser's single call slot: on a slow uplink each save timed
/// out and the send behind it waited. The save returns once the row holds the draft; pushes go
/// one at a time, each on the version the previous answer left, and only the newest draft
/// waiting goes up.
#[tokio::test]
async fn a_draft_save_returns_before_its_push_and_the_newest_draft_goes_up() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let sync = Arc::new(FakeSessionSyncRunner {
        gate: Some(tokio::sync::Semaphore::new(0)),
        server: Some(Arc::clone(&store)),
        ..Default::default()
    });
    let use_case = drafting_use_case(Arc::clone(&store), sync.clone());
    let save = async |draft| {
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            use_case.update_draft("conv-read", Some(draft)),
        )
        .await
        .expect("a draft save does not wait for the server")
        .expect("draft saved");
    };

    save("a").await;
    eventually(async || sync.settings.lock().await.len() == 1).await;
    save("ab").await;
    save("abc").await;
    let stored = store.get("conv-read").await.unwrap().unwrap();
    assert_eq!(stored.draft.as_deref(), Some("abc"));

    sync.gate.as_ref().unwrap().add_permits(8);
    eventually(async || {
        user_settings_version(&store.get("conv-read").await.unwrap().unwrap()) == 2
    })
    .await;
    let pushed: Vec<_> = sync
        .settings
        .lock()
        .await
        .iter()
        .map(|(_, base, patch)| (*base, patch.draft.clone().unwrap_or_default()))
        .collect();
    assert_eq!(pushed, [(0, "a".to_owned()), (1, "abc".to_owned())]);
    let stored = store.get("conv-read").await.unwrap().unwrap();
    assert_eq!(stored.draft.as_deref(), Some("abc"));
    assert_eq!(user_settings_version(&stored), 2);
}

/// A push that does not land must not lose the draft, even when another answer meanwhile wrote
/// an older draft over it: the user's draft goes back into the row.
#[tokio::test]
async fn a_draft_whose_push_fails_is_kept_over_an_older_answer() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let sync = Arc::new(FakeSessionSyncRunner {
        gate: Some(tokio::sync::Semaphore::new(0)),
        server: Some(Arc::clone(&store)),
        answer_older_then_fail: Some("older"),
        ..Default::default()
    });
    let use_case = drafting_use_case(Arc::clone(&store), sync.clone());

    use_case
        .update_draft("conv-read", Some("typed"))
        .await
        .unwrap();
    eventually(async || sync.settings.lock().await.len() == 1).await;
    sync.gate.as_ref().unwrap().add_permits(1);
    // Version 1 is the failed push's answer; the draft on top of it is the one put back.
    eventually(async || {
        let stored = store.get("conv-read").await.unwrap().unwrap();
        user_settings_version(&stored) == 1 && stored.draft.as_deref() == Some("typed")
    })
    .await;
}

async fn save_unread_conversation(store: &MemoryConversationStore) {
    let conversation = Conversation {
        conversation_id: "conv-read".to_string(),
        max_seq: 8,
        last_read_seq: 3,
        unread_count: 5,
        ..Default::default()
    };
    store.save_batch(&[conversation]).await.unwrap();
}

#[tokio::test]
async fn offline_mark_read_commits_the_watermark_and_retry_intent() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let use_case = command_use_case(
        Arc::clone(&store),
        Arc::new(FakeSessionSyncRunner {
            fail_read_ack: true,
            ..Default::default()
        }),
    );

    assert_eq!(use_case.mark_read("conv-read", 8).await.unwrap(), 0);
    let stored = store.get("conv-read").await.unwrap().unwrap();
    assert_eq!(stored.unread_count, 0);
    assert_eq!(stored.last_read_seq, 8);
    assert_eq!(crate::domain::pending_read_seq(&stored), Some(8));
}

#[tokio::test]
async fn mark_read_clears_local_unread_after_read_ack_succeeds() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let use_case = command_use_case(
        Arc::clone(&store),
        Arc::new(FakeSessionSyncRunner::default()),
    );

    let unread = use_case.mark_read("conv-read", 8).await.unwrap();

    assert_eq!(unread, 0);
    let stored = store.get("conv-read").await.unwrap().unwrap();
    assert_eq!(stored.unread_count, 0);
    assert_eq!(stored.last_read_seq, 8);
}

/// 没起名的成员集合群不写名字：标题在读取时由成员名拼接，名字列里不放 id。
#[tokio::test]
async fn an_unnamed_member_set_group_stores_no_name() {
    let store = Arc::new(MemoryConversationStore::new());
    let use_case = command_use_case(
        Arc::clone(&store),
        Arc::new(FakeSessionSyncRunner::default()),
    );
    let ids = ["alice".to_string(), "bob".to_string()];
    let unnamed = use_case
        .get_or_create_group_by_user_ids(&ids, None)
        .await
        .unwrap();
    assert_eq!(unnamed.display_name, "");
    assert_eq!(unnamed.member_preview.len(), 3);

    let named = use_case
        .get_or_create_group_by_user_ids(&ids, Some(" Weekend ride "))
        .await
        .unwrap();
    assert_eq!(named.display_name, "Weekend ride");
    let again = use_case
        .get_or_create_group_by_user_ids(&ids, None)
        .await
        .unwrap();
    assert_eq!(again.display_name, "Weekend ride", "a given name is kept");
}

/// 「全部消息通知」和其他会话偏好一样先写进本地会话。
#[tokio::test]
async fn notify_all_is_written_to_the_local_conversation() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let use_case = command_use_case(
        Arc::clone(&store),
        Arc::new(FakeSessionSyncRunner::default()),
    );

    use_case.set_notify_all("conv-read", true).await.unwrap();
    assert!(notify_all(&store.get("conv-read").await.unwrap().unwrap()));

    use_case.set_notify_all("conv-read", false).await.unwrap();
    assert!(!notify_all(&store.get("conv-read").await.unwrap().unwrap()));
}

/// Another writer (group do-not-disturb from the IM server, another device) moves the server's
/// settings version without telling this device. A toggle carries only its own setting and no
/// version, so it still lands instead of coming back as a conflict.
#[tokio::test]
async fn a_toggle_sends_only_its_setting_without_a_version_check() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let mut row = store.get("conv-read").await.unwrap().unwrap();
    apply_remote_settings_version(&mut row, 7);
    store.save_batch(&[row]).await.unwrap();
    let sync = Arc::new(FakeSessionSyncRunner::default());
    let use_case = drafting_use_case(Arc::clone(&store), Arc::clone(&sync));

    use_case.set_pinned("conv-read", true).await.unwrap();

    let settings = sync.settings.lock().await;
    let (conversation_id, base, patch) = &settings[0];
    assert_eq!(conversation_id, "conv-read");
    assert_eq!(*base, 0);
    assert_eq!(patch.is_pinned, Some(true));
    assert!(patch.is_muted.is_none() && patch.is_archived.is_none() && patch.draft.is_none());
}

#[tokio::test]
async fn clearing_chat_history_pushes_the_cutoff_to_the_settings_authority() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let sync = Arc::new(FakeSessionSyncRunner::default());
    let mut use_case = command_use_case(store.clone(), sync.clone());

    assert_eq!(
        use_case
            .clear_chat_history_for_self("conv-read")
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
    use_case.settings_sync = Some(sync.clone());
    use_case
        .clear_chat_history_for_self("conv-read")
        .await
        .unwrap();

    let settings = sync.settings.lock().await;
    assert_eq!(settings.len(), 1);
    let (conversation_id, base, patch) = &settings[0];
    assert_eq!(conversation_id, "conv-read");
    assert_eq!(*base, 0);
    assert_eq!(patch.clear_history_through_seq, Some(8));
    assert!(patch.is_pinned.is_none());
    assert!(patch.is_muted.is_none());
    assert!(patch.is_archived.is_none());
    assert!(patch.draft.is_none());
    assert!(patch.notify_all.is_none());
    let stored = store.get("conv-read").await.unwrap().unwrap();
    assert_eq!(stored.visible_after_seq, 0);
    assert_eq!(stored.unread_count, 5);
}

#[tokio::test]
async fn b09_offline_set_pinned_updates_local_marks_dirty_and_publishes_updated() {
    use crate::application::commands::conversation::operations::ConversationCommands;
    use crate::application::commands::session::SessionOperation;
    use crate::application::queries::ConversationViewAssembler;
    use crate::domain::is_settings_dirty;
    use crate::events::{ConversationEvent, EventBus, SdkEvent};

    struct OfflineSettingsSync;
    impl ConversationSettingsSync for OfflineSettingsSync {
        fn push_conversation_user_settings<'a>(
            &'a self,
            _conversation_id: &'a str,
            _base_settings_version: u64,
            _patch: ConversationUserSettingsPatch,
        ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
            Box::pin(async {
                Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "offline",
                ))
            })
        }

        fn ensure_conversation<'a>(
            &'a self,
            _conversation_id: &'a str,
            _conversation_type: crate::domain::conversation::model::ConversationType,
            _channel_id: &'a str,
            _member_ids: Vec<String>,
        ) -> Pin<Box<dyn Future<Output = Result<bool>> + Send + 'a>> {
            Box::pin(async { Ok(false) })
        }
    }
    impl SessionSyncRunner for OfflineSettingsSync {
        fn request_message_sync(&self, _: &str) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn request_message_sync_from_seq(&self, _: &str, _: u64, _: i32) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn send_read_ack(&self, _: &str, _: u64) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn request_participants_sync(&self, _: &str, _: i32) -> Pin<Box<dyn Future<Output = Result<Vec<ConversationParticipant>>> + Send + '_>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let sync: Arc<dyn ConversationSettingsSync> = Arc::new(OfflineSettingsSync);
    let use_case = Arc::new(ConversationCommandUseCase::new(
        &crate::runtime::executor::PlatformClock,
        Arc::clone(&store) as Arc<dyn ConversationStore>,
        Arc::new(RwLock::new("user-1".to_string())),
        Some(sync),
        None,
        &crate::runtime::executor::PlatformTasks,
    ));
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let assembler = Arc::new(ConversationViewAssembler::new(
        Arc::clone(&store) as Arc<dyn ConversationStore>,
        Arc::new(crate::infrastructure::MemoryUserProfileStore::new()),
    ));
    let commands = ConversationCommands::new(
        use_case,
        assembler,
        bus,
        SessionOperation::default(),
    );

    commands.set_pinned("conv-read", true).await.unwrap();
    let updated = store.get("conv-read").await.unwrap().unwrap();
    assert!(updated.is_pinned);
    assert!(is_settings_dirty(&updated));
    assert!(matches!(
        events.try_recv().ok(),
        Some(SdkEvent::Conversation(ConversationEvent::Updated { conversation_id }))
            if conversation_id == "conv-read"
    ));
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn b08_sqlite_delete_reports_clear_watermark_and_prevents_resurrection() {
    use crate::application::commands::EventDeduper;
    use crate::application::commands::notification::{
        NotificationHandlerRegistry, NotificationInboundPipeline,
    };
    use crate::application::commands::sync::apply::SyncApplyUseCase;
    use crate::application::commands::MessageDeduper;
    use crate::domain::IMMessage;
    use crate::domain::notification::port::InboundDelivery;
    use crate::domain::sync::ConversationsPage;
    use crate::domain::transaction::StorePorts;
    use crate::events::EventBus;
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, SqliteSyncCursorRepo,
        SqliteTimelineCoverageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    use flare_im_core_protocol::common::{
        Message as ProtoMessage, SingleConversationSyncRes, SyncSliceItem,
        sync_slice_item::Payload as ItemPayload,
    };

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    stores.cursors = Arc::new(SqliteSyncCursorRepo::new(pool.clone()));
    stores.timeline_coverage = Arc::new(SqliteTimelineCoverageRepo::new(pool));

    let cid_string = crate::domain::generate_single_chat_conversation_id("user-1", "peer-1");
    let cid = cid_string.as_str();
    let mut conv = Conversation::from_conversation_id(cid.to_string());
    conv.conversation_type = ConversationType::Single;
    conv.channel_id = "peer-1".to_string();
    conv.max_seq = 5;
    conv.last_read_seq = 5;
    stores.conversations.save_batch(&[conv.clone()]).await.unwrap();
    let msgs: Vec<IMMessage> = (1..=5)
        .map(|seq| {
            IMMessage::try_from(ProtoMessage {
                conversation_id: cid.into(),
                server_id: format!("s{seq}"),
                client_msg_id: format!("c{seq}"),
                sender_id: "peer-1".into(),
                conversation_seq: seq,
                ..Default::default()
            })
            .unwrap()
        })
        .collect();
    stores.messages.save_batch(&msgs).await.unwrap();
    stores
        .cursors
        .save_conversation_cursor(&crate::domain::SyncCursorVo {
            user_id: "user-1".into(),
            conversation_id: cid.into(),
            last_seq: 5,
            synced_at: 1,
        })
        .await
        .unwrap();

    let sync = Arc::new(FakeSessionSyncRunner::default());
    let use_case = ConversationCommandUseCase::new(
        &crate::runtime::executor::PlatformClock,
        stores.conversations.clone(),
        Arc::new(RwLock::new("user-1".to_string())),
        Some(sync.clone()),
        Some(stores.cursors.clone()),
        &crate::runtime::executor::PlatformTasks,
    )
    .with_timeline_coverage(stores.timeline_coverage.clone());

    use_case.delete(cid).await.unwrap();

    // 1. Must report clear_history_through_seq = 5 to server.
    {
        let pushed = sync.settings.lock().await;
        assert_eq!(pushed.len(), 1, "delete must report clear_history_through_seq");
        assert_eq!(pushed[0].2.clear_history_through_seq, Some(5));
    }
    // 2. Cursor must not reset to 0.
    let cursor = stores
        .cursors
        .get_conversation_cursor("user-1", cid)
        .await
        .unwrap()
        .expect("cursor watermark preserved after delete");
    assert_eq!(cursor.last_seq, 5);

    // 3. Re-syncing summary at max_seq = 5 and old page 1..=5 must NOT resurrect conversation/messages.
    let bus = EventBus::new();
    let ports = stores.store_ports();
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        ports,
        bus.clone(),
        EventDeduper::new(Some(64)),
        NotificationInboundPipeline::new(
            Arc::new(NotificationHandlerRegistry::new()),
            MessageDeduper::new(Some(64)),
            bus,
        ),
    );
    sync_apply
        .apply_conversations(
            "user-1",
            &ConversationsPage {
                conversations: vec![conv.clone()],
                has_more: false,
                next_cursor: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(
        stores.conversations.get(cid).await.unwrap().is_none(),
        "stale summary at deleted cutoff must not resurrect conversation"
    );

    let old_page = SingleConversationSyncRes {
        conversation_id: cid.into(),
        max_conversation_seq: 5,
        items: (1..=5)
            .map(|seq| SyncSliceItem {
                conversation_seq: seq,
                payload: Some(ItemPayload::Message(ProtoMessage {
                    conversation_id: cid.into(),
                    server_id: format!("s{seq}"),
                    client_msg_id: format!("c{seq}"),
                    sender_id: "peer-1".into(),
                    conversation_seq: seq,
                    ..Default::default()
                })),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    sync_apply
        .apply_single_conversation_page(
            cid,
            "user-1",
            0,
            &crate::domain::sync::SyncPage::from(&old_page),
            InboundDelivery::HistoryReplay,
        )
        .await
        .unwrap();
    assert!(stores.conversations.get(cid).await.unwrap().is_none());
    assert!(
        stores
            .messages
            .get_by_conversation(cid, u64::MAX, 20)
            .await
            .unwrap()
            .is_empty()
    );

    // 4. New message at seq = 6 arrives after deletion -> conversation revives with ONLY seq = 6
    // and visible_after_seq == 5 (old 1..=5 stay hidden).
    let new_page = SingleConversationSyncRes {
        conversation_id: cid.into(),
        max_conversation_seq: 6,
        items: vec![SyncSliceItem {
            conversation_seq: 6,
            payload: Some(ItemPayload::Message(ProtoMessage {
                conversation_id: cid.into(),
                server_id: "s6".into(),
                client_msg_id: "c6".into(),
                sender_id: "peer-1".into(),
                conversation_seq: 6,
                ..Default::default()
            })),
            ..Default::default()
        }],
        ..Default::default()
    };
    sync_apply
        .apply_single_conversation_page(
            cid,
            "user-1",
            5,
            &crate::domain::sync::SyncPage::from(&new_page),
            InboundDelivery::Live,
        )
        .await
        .unwrap();
    let revived = stores
        .conversations
        .get(cid)
        .await
        .unwrap()
        .expect("new message strictly above cutoff revives conversation");
    assert_eq!(revived.visible_after_seq, 5);
    assert_eq!(revived.max_seq, 6);
    let visible_msgs = stores
        .messages
        .get_by_conversation(cid, u64::MAX, 20)
        .await
        .unwrap();
    let seqs: Vec<u64> = visible_msgs.iter().map(|m| m.conversation_seq).collect();
    assert_eq!(seqs, vec![6], "only messages strictly after delete cutoff appear");
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn b10_sqlite_revoked_membership_blocks_late_messages_until_rejoin() {
    use crate::application::commands::EventDeduper;
    use crate::application::commands::MessageDeduper;
    use crate::application::commands::notification::{
        NotificationHandlerRegistry, NotificationInboundPipeline,
    };
    use crate::application::commands::sync::apply::SyncApplyUseCase;
    use crate::domain::IMMessage;
    use crate::domain::notification::port::InboundDelivery;
    use crate::domain::sync::ConversationsPage;
    use crate::events::EventBus;
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, SqliteSyncCursorRepo,
        SqliteTimelineCoverageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    use flare_im_core_protocol::common::{
        Message as ProtoMessage, SingleConversationSyncRes, SyncSliceItem,
        sync_slice_item::Payload as ItemPayload,
    };

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    stores.cursors = Arc::new(SqliteSyncCursorRepo::new(pool.clone()));
    stores.timeline_coverage = Arc::new(SqliteTimelineCoverageRepo::new(pool));

    let cid = "2Aroom-b10";
    let mut conv = Conversation::from_conversation_id(cid.to_string());
    conv.conversation_type = ConversationType::Group;
    conv.channel_id = "room-b10".to_string();
    conv.max_seq = 5;
    stores.conversations.save_batch(&[conv.clone()]).await.unwrap();

    // Mark membership revoked, then delete the local conversation.
    ConversationLocalLifecycle::mark_membership_revoked(
        &crate::runtime::executor::PlatformClock,
        stores.cursors.as_ref(),
        cid,
    )
    .await
    .unwrap();
    let use_case = ConversationCommandUseCase::new(
        &crate::runtime::executor::PlatformClock,
        stores.conversations.clone(),
        Arc::new(RwLock::new("user-1".to_string())),
        None,
        Some(stores.cursors.clone()),
        &crate::runtime::executor::PlatformTasks,
    )
    .with_timeline_coverage(stores.timeline_coverage.clone());
    use_case.delete(cid).await.unwrap();

    let bus = EventBus::new();
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        EventDeduper::new(Some(64)),
        NotificationInboundPipeline::new(
            Arc::new(NotificationHandlerRegistry::new()),
            MessageDeduper::new(Some(64)),
            bus,
        ),
    );

    // Late message seq = 6 and late summary max_seq = 6 must NOT resurrect the revoked conversation.
    let late_page = SingleConversationSyncRes {
        conversation_id: cid.into(),
        max_conversation_seq: 6,
        items: vec![SyncSliceItem {
            conversation_seq: 6,
            payload: Some(ItemPayload::Message(ProtoMessage {
                conversation_id: cid.into(),
                conversation_type: 2,
                channel_id: "room-b10".into(),
                server_id: "s6".into(),
                client_msg_id: "c6".into(),
                sender_id: "peer-2".into(),
                conversation_seq: 6,
                ..Default::default()
            })),
            ..Default::default()
        }],
        ..Default::default()
    };
    sync_apply
        .apply_single_conversation_page(
            cid,
            "user-1",
            5,
            &crate::domain::sync::SyncPage::from(&late_page),
            InboundDelivery::Live,
        )
        .await
        .unwrap();
    let mut late_summary = conv.clone();
    late_summary.max_seq = 6;
    sync_apply
        .apply_conversations(
            "user-1",
            &ConversationsPage {
                conversations: vec![late_summary],
                has_more: false,
                next_cursor: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(
        stores.conversations.get(cid).await.unwrap().is_none(),
        "late messages/summaries must not resurrect a membership-revoked conversation"
    );
    assert!(
        stores
            .messages
            .get_by_conversation(cid, u64::MAX, 20)
            .await
            .unwrap()
            .is_empty()
    );

    // Rejoining clears membership revocation; subsequent messages/summaries appear normally.
    let floor = ConversationLocalLifecycle::clear_membership_revoked(stores.cursors.as_ref(), cid)
        .await
        .unwrap();
    assert_eq!(floor, Some(5));
    let rejoin_page = SingleConversationSyncRes {
        conversation_id: cid.into(),
        max_conversation_seq: 7,
        items: vec![SyncSliceItem {
            conversation_seq: 7,
            payload: Some(ItemPayload::Message(ProtoMessage {
                conversation_id: cid.into(),
                conversation_type: 2,
                channel_id: "room-b10".into(),
                server_id: "s7".into(),
                client_msg_id: "c7".into(),
                sender_id: "peer-2".into(),
                conversation_seq: 7,
                ..Default::default()
            })),
            ..Default::default()
        }],
        ..Default::default()
    };
    sync_apply
        .apply_single_conversation_page(
            cid,
            "user-1",
            5,
            &crate::domain::sync::SyncPage::from(&rejoin_page),
            InboundDelivery::Live,
        )
        .await
        .unwrap();
    let restored = stores
        .conversations
        .get(cid)
        .await
        .unwrap()
        .expect("rejoining restores conversation normally");
    assert_eq!(restored.max_seq, 7);
    let msgs: Vec<IMMessage> = stores
        .messages
        .get_by_conversation(cid, u64::MAX, 20)
        .await
        .unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].conversation_seq, 7);
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn b10_sqlite_membership_revoked_without_delete_keeps_local_history_readable() {
    use crate::domain::IMMessage;
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, SqliteSyncCursorRepo,
        SqliteTimelineCoverageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    use flare_im_core_protocol::common::Message as ProtoMessage;

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    stores.cursors = Arc::new(SqliteSyncCursorRepo::new(pool.clone()));
    stores.timeline_coverage = Arc::new(SqliteTimelineCoverageRepo::new(pool));

    let cid = "2Aroom-p1-1-readable";
    let mut conv = Conversation::from_conversation_id(cid.to_string());
    conv.conversation_type = ConversationType::Group;
    conv.channel_id = "room-p1-1-readable".to_string();
    conv.max_seq = 5;
    stores.conversations.save_batch(&[conv]).await.unwrap();
    let msgs: Vec<IMMessage> = (1..=5)
        .map(|seq| {
            IMMessage::try_from(ProtoMessage {
                conversation_id: cid.into(),
                conversation_type: 2,
                channel_id: "room-p1-1-readable".into(),
                server_id: format!("s{seq}"),
                client_msg_id: format!("c{seq}"),
                sender_id: "peer-1".into(),
                conversation_seq: seq,
                ..Default::default()
            })
            .unwrap()
        })
        .collect();
    stores.messages.save_batch(&msgs).await.unwrap();

    // Mark membership revoked WITHOUT deleting the local conversation row.
    ConversationLocalLifecycle::mark_membership_revoked(
        &crate::runtime::executor::PlatformClock,
        stores.cursors.as_ref(),
        cid,
    )
    .await
    .unwrap();

    let tombstone = ConversationLocalLifecycle::read_tombstone(stores.cursors.as_ref(), cid)
        .await
        .unwrap()
        .expect("membership_revoked tombstone must exist");
    assert!(tombstone.membership_revoked);
    assert_eq!(
        tombstone.deleted_through_seq, 0,
        "P1-1: marking membership_revoked without delete must not advance deleted_through_seq"
    );

    let visible = stores
        .messages
        .get_by_conversation(cid, u64::MAX, 20)
        .await
        .unwrap();
    assert_eq!(
        visible.len(),
        5,
        "P1-1: local history 1..=5 must remain readable while conversation row still exists"
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn b10_sqlite_delete_then_revoke_then_rejoin_preserves_b08_delete_watermark() {
    use crate::application::commands::EventDeduper;
    use crate::application::commands::MessageDeduper;
    use crate::application::commands::notification::{
        NotificationHandlerRegistry, NotificationInboundPipeline,
    };
    use crate::application::commands::sync::apply::SyncApplyUseCase;
    use crate::domain::IMMessage;
    use crate::domain::notification::port::InboundDelivery;
    use crate::domain::sync::ConversationsPage;
    use crate::events::EventBus;
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, SqliteSyncCursorRepo,
        SqliteTimelineCoverageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    use flare_im_core_protocol::common::{
        Message as ProtoMessage, SingleConversationSyncRes, SyncSliceItem,
        sync_slice_item::Payload as ItemPayload,
    };

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    stores.cursors = Arc::new(SqliteSyncCursorRepo::new(pool.clone()));
    stores.timeline_coverage = Arc::new(SqliteTimelineCoverageRepo::new(pool));

    let cid = "2Aroom-p1-1-watermark";
    let mut conv = Conversation::from_conversation_id(cid.to_string());
    conv.conversation_type = ConversationType::Group;
    conv.channel_id = "room-p1-1-watermark".to_string();
    conv.max_seq = 5;
    stores.conversations.save_batch(&[conv.clone()]).await.unwrap();
    let msgs: Vec<IMMessage> = (1..=5)
        .map(|seq| {
            IMMessage::try_from(ProtoMessage {
                conversation_id: cid.into(),
                conversation_type: 2,
                channel_id: "room-p1-1-watermark".into(),
                server_id: format!("s{seq}"),
                client_msg_id: format!("c{seq}"),
                sender_id: "peer-1".into(),
                conversation_seq: seq,
                ..Default::default()
            })
            .unwrap()
        })
        .collect();
    stores.messages.save_batch(&msgs).await.unwrap();

    // Step 1: B-08 delete (cutoff = 5).
    let use_case = ConversationCommandUseCase::new(
        &crate::runtime::executor::PlatformClock,
        stores.conversations.clone(),
        Arc::new(RwLock::new("user-1".to_string())),
        None,
        Some(stores.cursors.clone()),
        &crate::runtime::executor::PlatformTasks,
    )
    .with_timeline_coverage(stores.timeline_coverage.clone());
    use_case.delete(cid).await.unwrap();

    // Step 2: mark_membership_revoked, then Step 3: clear_membership_revoked (rejoin).
    ConversationLocalLifecycle::mark_membership_revoked(
        &crate::runtime::executor::PlatformClock,
        stores.cursors.as_ref(),
        cid,
    )
    .await
    .unwrap();
    let floor = ConversationLocalLifecycle::clear_membership_revoked(stores.cursors.as_ref(), cid)
        .await
        .unwrap();
    assert_eq!(floor, Some(5));

    let remaining = ConversationLocalLifecycle::read_tombstone(stores.cursors.as_ref(), cid)
        .await
        .unwrap()
        .expect("P1-1: clear_membership_revoked must retain B-08 delete tombstone when deleted_through_seq > 0");
    assert!(!remaining.membership_revoked);
    assert_eq!(remaining.deleted_through_seq, 5);

    // Old sync page (1..=5) and old summary (max_seq = 5) must NOT resurrect deleted history.
    let bus = EventBus::new();
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        EventDeduper::new(Some(64)),
        NotificationInboundPipeline::new(
            Arc::new(NotificationHandlerRegistry::new()),
            MessageDeduper::new(Some(64)),
            bus,
        ),
    );
    let old_page = SingleConversationSyncRes {
        conversation_id: cid.into(),
        max_conversation_seq: 5,
        items: (1..=5)
            .map(|seq| SyncSliceItem {
                conversation_seq: seq,
                payload: Some(ItemPayload::Message(ProtoMessage {
                    conversation_id: cid.into(),
                    conversation_type: 2,
                    channel_id: "room-p1-1-watermark".into(),
                    server_id: format!("s{seq}"),
                    client_msg_id: format!("c{seq}"),
                    sender_id: "peer-1".into(),
                    conversation_seq: seq,
                    ..Default::default()
                })),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    sync_apply
        .apply_single_conversation_page(
            cid,
            "user-1",
            0,
            &crate::domain::sync::SyncPage::from(&old_page),
            InboundDelivery::HistoryReplay,
        )
        .await
        .unwrap();
    sync_apply
        .apply_conversations(
            "user-1",
            &ConversationsPage {
                conversations: vec![conv],
                has_more: false,
                next_cursor: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(
        stores.conversations.get(cid).await.unwrap().is_none(),
        "P1-1: old summary 1..=5 must not resurrect deleted conversation after rejoin"
    );
    assert!(
        stores
            .messages
            .get_by_conversation(cid, u64::MAX, 20)
            .await
            .unwrap()
            .is_empty(),
        "P1-1: old messages 1..=5 must not resurrect after rejoin"
    );

    // New message seq = 6 revives the conversation with visible_after_seq = 5.
    let new_page = SingleConversationSyncRes {
        conversation_id: cid.into(),
        max_conversation_seq: 6,
        items: vec![SyncSliceItem {
            conversation_seq: 6,
            payload: Some(ItemPayload::Message(ProtoMessage {
                conversation_id: cid.into(),
                conversation_type: 2,
                channel_id: "room-p1-1-watermark".into(),
                server_id: "s6".into(),
                client_msg_id: "c6".into(),
                sender_id: "peer-1".into(),
                conversation_seq: 6,
                ..Default::default()
            })),
            ..Default::default()
        }],
        ..Default::default()
    };
    sync_apply
        .apply_single_conversation_page(
            cid,
            "user-1",
            5,
            &crate::domain::sync::SyncPage::from(&new_page),
            InboundDelivery::Live,
        )
        .await
        .unwrap();
    let revived = stores
        .conversations
        .get(cid)
        .await
        .unwrap()
        .expect("new message seq = 6 revives conversation");
    assert_eq!(revived.visible_after_seq, 5);
    let visible = stores
        .messages
        .get_by_conversation(cid, u64::MAX, 20)
        .await
        .unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].conversation_seq, 6);
}

async fn assert_rejected_pin_rollback_and_dirty_semantics(store: Arc<dyn ConversationStore>) {
    use crate::domain::is_settings_dirty;

    struct RejectingSettingsSync;
    impl ConversationSettingsSync for RejectingSettingsSync {
        fn push_conversation_user_settings<'a>(
            &'a self,
            _conversation_id: &'a str,
            _base_settings_version: u64,
            _patch: ConversationUserSettingsPatch,
        ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
            Box::pin(async {
                Err(CoreSdkError::localized(
                    ErrorCode::PermissionDenied,
                    "settings update rejected by server",
                ))
            })
        }

        fn ensure_conversation<'a>(
            &'a self,
            _conversation_id: &'a str,
            _conversation_type: crate::domain::conversation::model::ConversationType,
            _channel_id: &'a str,
            _member_ids: Vec<String>,
        ) -> Pin<Box<dyn Future<Output = Result<bool>> + Send + 'a>> {
            Box::pin(async { Ok(false) })
        }
    }
    impl SessionSyncRunner for RejectingSettingsSync {
        fn request_message_sync(&self, _: &str) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn request_message_sync_from_seq(&self, _: &str, _: u64, _: i32) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn send_read_ack(&self, _: &str, _: u64) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn request_participants_sync(&self, _: &str, _: i32) -> Pin<Box<dyn Future<Output = Result<Vec<ConversationParticipant>>> + Send + '_>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    struct OfflineSettingsSync;
    impl ConversationSettingsSync for OfflineSettingsSync {
        fn push_conversation_user_settings<'a>(
            &'a self,
            _conversation_id: &'a str,
            _base_settings_version: u64,
            _patch: ConversationUserSettingsPatch,
        ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
            Box::pin(async { Err(CoreSdkError::localized(ErrorCode::NotConnected, "offline")) })
        }

        fn ensure_conversation<'a>(
            &'a self,
            _conversation_id: &'a str,
            _conversation_type: crate::domain::conversation::model::ConversationType,
            _channel_id: &'a str,
            _member_ids: Vec<String>,
        ) -> Pin<Box<dyn Future<Output = Result<bool>> + Send + 'a>> {
            Box::pin(async { Ok(false) })
        }
    }
    impl SessionSyncRunner for OfflineSettingsSync {
        fn request_message_sync(&self, _: &str) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn request_message_sync_from_seq(&self, _: &str, _: u64, _: i32) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn send_read_ack(&self, _: &str, _: u64) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async { Ok(()) })
        }
        fn request_participants_sync(&self, _: &str, _: i32) -> Pin<Box<dyn Future<Output = Result<Vec<ConversationParticipant>>> + Send + '_>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    // Case 1 (!was_dirty): rejected pin rolls back is_pinned AND clears settings_dirty.
    let cid_clean = "conv-p1-2-clean";
    let mut clean = Conversation::from_conversation_id(cid_clean.to_string());
    clean.is_pinned = false;
    apply_remote_settings_version(&mut clean, 3);
    store.save_batch(&[clean]).await.unwrap();

    let rejecting = ConversationCommandUseCase::new(
        &crate::runtime::executor::PlatformClock,
        Arc::clone(&store),
        Arc::new(RwLock::new("user-1".to_string())),
        Some(Arc::new(RejectingSettingsSync)),
        None,
        &crate::runtime::executor::PlatformTasks,
    );
    let err = rejecting.set_pinned(cid_clean, true).await.unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::PermissionDenied));
    let updated = store.get(cid_clean).await.unwrap().unwrap();
    assert!(
        !updated.is_pinned,
        "P1-2: rejected set_pinned must roll back is_pinned to previous"
    );
    assert!(
        !is_settings_dirty(&updated),
        "P1-2: rejected set_pinned on clean row must clear settings_dirty to 0"
    );

    // Case 2 (was_dirty == true): rejected pin rolls back is_pinned but preserves prior offline dirty state.
    let cid_dirty = "conv-p2-1-dirty";
    let mut pre_dirty = Conversation::from_conversation_id(cid_dirty.to_string());
    pre_dirty.is_pinned = false;
    pre_dirty.is_muted = false;
    apply_remote_settings_version(&mut pre_dirty, 3);
    store.save_batch(&[pre_dirty]).await.unwrap();

    let offline = ConversationCommandUseCase::new(
        &crate::runtime::executor::PlatformClock,
        Arc::clone(&store),
        Arc::new(RwLock::new("user-1".to_string())),
        Some(Arc::new(OfflineSettingsSync)),
        None,
        &crate::runtime::executor::PlatformTasks,
    );
    offline.set_muted(cid_dirty, true).await.unwrap();
    let after_mute = store.get(cid_dirty).await.unwrap().unwrap();
    assert!(after_mute.is_muted);
    assert!(is_settings_dirty(&after_mute));

    let err = rejecting.set_pinned(cid_dirty, true).await.unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::PermissionDenied));
    let after_reject = store.get(cid_dirty).await.unwrap().unwrap();
    assert!(!after_reject.is_pinned);
    assert!(
        after_reject.is_muted,
        "P2-1: previously mutated is_muted must stay intact"
    );
    assert!(
        is_settings_dirty(&after_reject),
        "P2-1: previously dirty flag must not be wiped when rolling back another rejected field"
    );
}

#[tokio::test]
async fn b09_memory_rejected_pin_rollback_clears_or_preserves_dirty_flag() {
    let store: Arc<dyn ConversationStore> = Arc::new(MemoryConversationStore::new());
    assert_rejected_pin_rollback_and_dirty_semantics(store).await;
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn b09_sqlite_rejected_pin_rollback_clears_or_preserves_dirty_flag() {
    use crate::infrastructure::persistence::{SqliteConversationRepo, sqlite_init_schema};

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let store: Arc<dyn ConversationStore> = Arc::new(SqliteConversationRepo::new(pool));
    assert_rejected_pin_rollback_and_dirty_semantics(store).await;
}
