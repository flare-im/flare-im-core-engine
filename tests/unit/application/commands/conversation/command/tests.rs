use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::RwLock;

use super::*;
use crate::domain::Conversation;
use crate::domain::{ConversationReader, ConversationWriter};
use crate::infrastructure::persistence::memory_im::MemoryConversationStore;

struct FakeSessionSyncRunner {
    fail_read_ack: bool,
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
        Arc::new(FakeSessionSyncRunner {
            fail_read_ack: false,
        }),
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
        Arc::new(FakeSessionSyncRunner {
            fail_read_ack: false,
        }),
    );
    let ids = ["alice".to_string(), "bob".to_string()];
    let unnamed = use_case.get_group_by_user_ids(&ids, None).await.unwrap();
    assert_eq!(unnamed.display_name, "");
    assert_eq!(unnamed.member_preview.len(), 3);

    let named = use_case
        .get_group_by_user_ids(&ids, Some(" Weekend ride "))
        .await
        .unwrap();
    assert_eq!(named.display_name, "Weekend ride");
    let again = use_case.get_group_by_user_ids(&ids, None).await.unwrap();
    assert_eq!(again.display_name, "Weekend ride", "a given name is kept");
}

/// 「全部消息通知」和其他会话偏好一样先写进本地会话。
#[tokio::test]
async fn notify_all_is_written_to_the_local_conversation() {
    let store = Arc::new(MemoryConversationStore::new());
    save_unread_conversation(&store).await;
    let use_case = command_use_case(
        Arc::clone(&store),
        Arc::new(FakeSessionSyncRunner {
            fail_read_ack: false,
        }),
    );

    use_case.set_notify_all("conv-read", true).await.unwrap();
    assert!(notify_all(&store.get("conv-read").await.unwrap().unwrap()));

    use_case.set_notify_all("conv-read", false).await.unwrap();
    assert!(!notify_all(&store.get("conv-read").await.unwrap().unwrap()));
}
