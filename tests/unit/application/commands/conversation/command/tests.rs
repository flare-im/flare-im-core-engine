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
