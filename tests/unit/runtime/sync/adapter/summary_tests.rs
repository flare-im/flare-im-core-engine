use super::*;
use crate::application::queries::ConversationViewAssembler;
use crate::domain::SyncPolicy;
use crate::domain::content::policy::preview_storage::{decode_or_user_text, keys};
use crate::domain::sync::ConversationsPage;
use flare_im_core_protocol::common::{MessageContent, MessageType, TextContent, message_content};

fn text_item(seq: u64, at: i64, text: &str) -> SyncSliceItem {
    let mut row = message(seq);
    row.created_at = at;
    row.message_type = MessageType::Text.into();
    row.content = Some(MessageContent {
        content: Some(message_content::Content::Text(TextContent {
            text: text.into(),
            ..Default::default()
        })),
    });
    SyncSliceItem {
        conversation_seq: seq,
        created_at: at,
        payload: Some(ItemPayload::Message(row)),
    }
}

async fn check_offline_summary(stores: StoreProvider, recalled_last: bool) {
    let (adapter, stores) = adapter_with_stores(stores).await;
    let run = SyncRunContext::initial_login();
    let old = page(vec![text_item(1, 1_000, "old")], 1, false);
    adapter
        .apply_single_page(&run, CONVERSATION, response(old), 0, "")
        .await
        .unwrap();
    let list = ConversationViewAssembler::new(
        stores.conversations.clone(),
        stores.user_profiles_reader.clone().unwrap(),
    )
    .with_message_reader(stores.messages.clone());
    let cached = list.list(false).await.unwrap();
    assert_eq!(cached[0].last_message_id.as_deref(), Some("s1"));

    // Another device has synced past this update. A bare timestamp requests
    // summaries at or after it, with conversation ID as the tie breaker.
    let start =
        SyncPolicy::select_conversation_cursor_ms(Some(1_000), Some(9_000_000), cached.len());
    let mut removed = text_item(2, 7_200_000, "removed");
    let items = if recalled_last {
        // Multi-conversation catch-up sends the final status and a tombstone
        // for the event slot. A single-chat page can carry the event itself.
        let Some(ItemPayload::Message(message)) = &mut removed.payload else {
            unreachable!()
        };
        message.status = flare_im_core_protocol::common::MessageStatus::Recalled.into();
        vec![removed, tombstone_item(3)]
    } else {
        vec![
            removed,
            recall_item(2, 3),
            text_item(4, 7_800_000, "latest"),
        ]
    };
    let max_seq = items.last().unwrap().conversation_seq;
    let summary = Conversation {
        conversation_id: CONVERSATION.into(),
        max_seq,
        updated_at: 8_000_000,
        ..Default::default()
    };
    let mut summaries = ConversationsPage::default();
    if summary.updated_at >= start.selected_cursor_ms.unwrap() {
        summaries.conversations.push(summary);
    }
    let applied = adapter
        .sync_apply_use_case
        .apply_conversations(USER, &summaries)
        .await
        .unwrap();
    for id in applied.message_sync_conversation_ids {
        assert_eq!(id, CONVERSATION);
        let reply = response(page(items.clone(), max_seq, false));
        adapter
            .apply_single_page(&run, &id, reply, cursor(&stores).await, "")
            .await
            .unwrap();
    }

    // No timeline open, manual sync or foreground pull.
    let row = list.list(false).await.unwrap().pop().unwrap();
    assert_latest_preview(row, recalled_last);
    let removed = stores.messages.get("s2").await.unwrap().unwrap();
    assert!(removed.is_recalled);
    assert_eq!(cursor(&stores).await, max_seq);
}

fn assert_latest_preview(
    row: crate::domain::conversation::model::ConversationView,
    recalled_last: bool,
) {
    let expected_id = if recalled_last { "s2" } else { "s4" };
    assert_eq!(row.last_message_id.as_deref(), Some(expected_id));
    assert_eq!(
        row.last_message_at,
        Some(if recalled_last { 7_200_000 } else { 7_800_000 })
    );
    let preview = row.last_message_preview.unwrap();
    assert_eq!(row.last_message.unwrap().text, preview);
    let preview = decode_or_user_text(&preview);
    if recalled_last {
        assert_eq!(preview.k, keys::SYSTEM);
        assert_eq!(preview.a.event_kind.as_deref(), Some("message.recalled"));
    } else {
        assert_eq!(preview.a.text.as_deref(), Some("latest"));
    }
}

#[tokio::test]
async fn offline_summary_shows_the_newest_text_or_recall_without_opening_chat() {
    for recalled_last in [false, true] {
        check_offline_summary(in_memory_im_provider(), recalled_last).await;
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
pub(super) async fn sqlite_stores() -> StoreProvider {
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, SqliteSyncCursorRepo,
        SqliteTimelineCoverageRepo, sqlite_init_schema,
    };
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    stores.cursors = Arc::new(SqliteSyncCursorRepo::new(pool.clone()));
    stores.timeline_coverage = Arc::new(SqliteTimelineCoverageRepo::new(pool));
    stores
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn sqlite_offline_summary_shows_the_newest_text_or_recall_without_opening_chat() {
    for recalled_last in [false, true] {
        check_offline_summary(sqlite_stores().await, recalled_last).await;
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
fn cached_message_mutations() -> [Event; 2] {
    use flare_im_core_protocol::common::{MessageEditEvent, event::Payload};

    let Some(ItemPayload::Message(edited)) = text_item(1, 1_000, "edited").payload else {
        unreachable!()
    };
    let edit = Event {
        conversation_id: CONVERSATION.into(),
        conversation_seq: 2,
        event_id: "edit-2".into(),
        r#type: EventType::EventMessageEdit.into(),
        payload: Some(Payload::Edit(MessageEditEvent {
            server_msg_id: "s1".into(),
            new_content: edited.content,
            ..Default::default()
        })),
        ..Default::default()
    };
    let Some(ItemPayload::Event(recall)) = recall_item(1, 3).payload else {
        unreachable!()
    };
    [edit, recall]
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn sqlite_offline_summary_refreshes_cached_message_on_edit_then_recall() {
    use crate::application::queries::timeline::view_refresh::view_refresh_plan;

    let (first, stores) = adapter_with_stores(sqlite_stores().await).await;
    let cached = page(vec![text_item(1, 1_000, "original")], 1, false);
    first
        .apply_single_page(
            &SyncRunContext::initial_login(),
            CONVERSATION,
            response(cached),
            0,
            "",
        )
        .await
        .unwrap();
    drop(first);
    let (adapter, stores) = adapter_with_stores(stores).await;
    let list = ConversationViewAssembler::new(
        stores.conversations.clone(),
        stores.user_profiles_reader.clone().unwrap(),
    )
    .with_message_reader(stores.messages.clone());
    for event in cached_message_mutations() {
        let mut events = adapter.bus.subscribe_raw();
        let replay = || {
            adapter
                .sync_apply_use_case
                .apply_critical_events(USER, std::slice::from_ref(&event))
        };
        assert_eq!(replay().await, [event.conversation_seq]);
        let row = list.list(false).await.unwrap().pop().unwrap();
        assert_eq!(row.last_message_id.as_deref(), Some("s1"));
        assert_eq!(row.last_message_at, Some(1_000));
        assert_eq!(cursor(&stores).await, 1);
        let preview = row.last_message_preview.unwrap();
        assert_eq!(row.last_message.unwrap().text, preview);
        let preview = decode_or_user_text(&preview);
        let saved = stores.messages.get("s1").await.unwrap().unwrap();
        if event.r#type == i32::from(EventType::EventMessageEdit) {
            assert!(saved.is_edited);
            assert_eq!(preview.a.text.as_deref(), Some("edited"));
        } else {
            assert!(saved.is_recalled);
            assert_eq!(preview.k, keys::SYSTEM);
            assert_eq!(preview.a.event_kind.as_deref(), Some("message.recalled"));
        }
        let refreshes = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| view_refresh_plan(&event))
            .filter(|plan| plan.refresh_conversation_lists)
            .count();
        assert_eq!(refreshes, 1, "list refresh for {}", event.event_id);
        assert_eq!(replay().await, [event.conversation_seq]);
        assert!(
            events.try_recv().is_err(),
            "duplicate replay must be silent"
        );
    }
}

async fn assert_same_version_confirmed_settings_clears_dirty(stores: StoreProvider) {
    use crate::domain::conversation::model::user_settings::ConfirmedConversationSettings;
    use crate::domain::{
        apply_remote_settings_version, is_settings_dirty, mark_settings_dirty,
        user_settings_version,
    };

    let (adapter, stores) = adapter_with_stores(stores).await;
    let mut conv = Conversation::from_conversation_id(CONVERSATION.into());
    conv.is_pinned = true;
    apply_remote_settings_version(&mut conv, 4);
    mark_settings_dirty(&mut conv);
    stores.conversations.save_batch(&[conv]).await.unwrap();
    let before = stores.conversations.get(CONVERSATION).await.unwrap().unwrap();
    assert!(is_settings_dirty(&before));
    assert_eq!(user_settings_version(&before), 4);

    // Stale remote summary via save_batch (version <= 4) MUST still respect local dirty settings.
    let mut stale_summary = Conversation::from_conversation_id(CONVERSATION.into());
    stale_summary.is_pinned = false;
    apply_remote_settings_version(&mut stale_summary, 4);
    stores.conversations.save_batch(&[stale_summary]).await.unwrap();
    let after_stale = stores.conversations.get(CONVERSATION).await.unwrap().unwrap();
    assert!(
        after_stale.is_pinned && is_settings_dirty(&after_stale),
        "stale remote summary save_batch must keep local dirty preference intact"
    );

    // Server confirms the push with the SAME settings_version (4): dirty must clear to "0".
    adapter
        .apply_confirmed_conversation_settings(
            CONVERSATION,
            ConfirmedConversationSettings {
                history_cleared_through_seq: None,
                is_pinned: true,
                is_muted: false,
                is_mention_only: false,
                is_archived: false,
                draft: String::new(),
                notify_all: false,
                settings_version: 4,
            },
        )
        .await
        .unwrap();

    let after = stores.conversations.get(CONVERSATION).await.unwrap().unwrap();
    assert!(after.is_pinned);
    assert_eq!(user_settings_version(&after), 4);
    assert!(
        !is_settings_dirty(&after),
        "P1-2: same-version confirmation in push_conversation_user_settings must clear EXT_SETTINGS_DIRTY to 0"
    );
}

#[tokio::test]
async fn b09_memory_confirmed_same_version_settings_clears_dirty() {
    assert_same_version_confirmed_settings_clears_dirty(in_memory_im_provider()).await;
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn b09_sqlite_confirmed_same_version_settings_clears_dirty() {
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, SqliteSyncCursorRepo,
        SqliteTimelineCoverageRepo, sqlite_init_schema,
    };

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    stores.cursors = Arc::new(SqliteSyncCursorRepo::new(pool.clone()));
    stores.timeline_coverage = Arc::new(SqliteTimelineCoverageRepo::new(pool));
    assert_same_version_confirmed_settings_clears_dirty(stores).await;
}
