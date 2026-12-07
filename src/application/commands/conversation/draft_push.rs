//! 草稿上行：本地写好就返回，推送在后台一条一条走。
//!
//! 浏览器里调用是串行的。草稿保存若在调用里等服务端往返，上行一慢（同一浏览器在传大文件）就超时，
//! 还挡住紧跟其后的发送——发送前会先清空草稿。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::application::commands::sync::tasks::conversation_settings_sync::{
    ConversationSettingsSync, ConversationUserSettingsPatch,
};
use crate::domain::session::port::TaskSpawner;
use crate::domain::{ConversationStore, mark_settings_dirty, user_settings_version};

/// The newest unsent draft per conversation ("" clears), and whether a pusher is running.
#[derive(Default)]
struct Queue {
    running: bool,
    pending: BTreeMap<String, String>,
}

#[derive(Clone)]
pub(super) struct DraftPushes {
    queue: Arc<Mutex<Queue>>,
    /// One settings push at a time, each reading its base version when it goes: two pushes on
    /// the same version would make the server refuse the second.
    pub(super) turn: Arc<tokio::sync::Mutex<()>>,
    tasks: &'static dyn TaskSpawner,
    store: Arc<dyn ConversationStore>,
    sync: Option<Arc<dyn ConversationSettingsSync>>,
}

impl DraftPushes {
    pub(super) fn new(
        tasks: &'static dyn TaskSpawner,
        store: Arc<dyn ConversationStore>,
        sync: Option<Arc<dyn ConversationSettingsSync>>,
    ) -> Self {
        Self {
            queue: Arc::default(),
            turn: Arc::default(),
            tasks,
            store,
            sync,
        }
    }

    /// Queues `draft` for the server, replacing an older one still waiting, and starts the pusher
    /// unless it is running.
    pub(super) fn schedule(&self, conversation_id: &str, draft: &str) {
        let Some(sync) = self.sync.clone() else {
            return;
        };
        {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue
                .pending
                .insert(conversation_id.to_owned(), draft.to_owned());
            if std::mem::replace(&mut queue.running, true) {
                return;
            }
        }
        let pushes = self.clone();
        self.tasks
            .detach(Box::pin(async move { pushes.drain(sync).await }));
    }

    async fn drain(self, sync: Arc<dyn ConversationSettingsSync>) {
        while let Some((conversation_id, draft)) = self.next() {
            let _turn = self.turn.lock().await;
            let base = match self.store.get(&conversation_id).await {
                Ok(Some(conversation)) => user_settings_version(&conversation),
                Ok(None) => continue,
                Err(error) => {
                    tracing::debug!(%error, "draft push skipped; settings sync retries it");
                    continue;
                }
            };
            let patch = ConversationUserSettingsPatch {
                draft: Some(draft.clone()),
                ..Default::default()
            };
            let Err(error) = sync
                .push_conversation_user_settings(&conversation_id, base, patch)
                .await
            else {
                continue;
            };
            tracing::debug!(%error, "draft push failed; settings sync retries it");
            let superseded = self
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending
                .contains_key(&conversation_id);
            if !superseded {
                self.keep_for_settings_sync(&conversation_id, &draft).await;
            }
        }
    }

    /// Another settings push answering meanwhile writes the server's older draft and marks the row
    /// clean; put the user's draft back, dirty, so settings sync sends it later.
    async fn keep_for_settings_sync(&self, conversation_id: &str, draft: &str) {
        let draft = Some(draft).filter(|draft| !draft.is_empty());
        let kept = async {
            self.store.update_draft(conversation_id, draft).await?;
            if let Some(mut conversation) = self.store.get(conversation_id).await? {
                mark_settings_dirty(&mut conversation);
                self.store.save_batch(&[conversation]).await?;
            }
            crate::error::Result::Ok(())
        };
        if let Err(error) = kept.await {
            tracing::warn!(%error, "unsent draft could not be kept for settings sync");
        }
    }

    fn next(&self) -> Option<(String, String)> {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let next = queue.pending.pop_first();
        queue.running = next.is_some();
        next
    }
}
