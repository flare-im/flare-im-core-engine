use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use super::*;
use crate::domain::Conversation;
use crate::domain::{ConversationReader, ConversationWriter};
use crate::infrastructure::persistence::memory_im::MemoryConversationStore;

#[derive(Default)]
struct FakeSessionSyncRunner {
    fail_read_ack: bool,
    settings: Mutex<Vec<(String, u64, ConversationUserSettingsPatch)>>,
}

impl ConversationSettingsSync for FakeSessionSyncRunner {
    fn push_conversation_user_settings<'a>(
        &'a self,
        conversation_id: &'a str,
        base_settings_version: u64,
        patch: ConversationUserSettingsPatch,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            self.settings.lock().await.push((
                conversation_id.to_owned(),
                base_settings_version,
                patch,
            ));
            Ok(())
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
        store,
        messages: None,
        cursors: None,
        timeline_coverage: None,
        current_user_id: Arc::new(RwLock::new("hugo".to_string())),
        identity_service: ConversationIdentityService,
        read_service: ConversationReadService,
        settings_sync: None,
        read_ack_sync: Some(read_ack_sync),
    }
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
