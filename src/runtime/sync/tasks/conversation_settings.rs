//! 会话用户偏好上行同步（Background）：补偿 `settings_dirty` 的 pending 写入。

use std::pin::Pin;
use std::sync::Arc;

use tracing::{debug, warn};

use super::super::SyncProtocolAdapter;
use crate::application::ConversationLocalLifecycle;
use crate::application::commands::sync::tasks::conversation_settings_sync::ConversationUserSettingsPatch;
use crate::domain::is_settings_dirty;
use crate::domain::sync::model::{SyncFailurePolicy, SyncMode, SyncTaskResult};
use crate::extension::sync::{SyncContext, SyncResult, SyncTask};

pub struct ConversationSettingsSyncTask(pub(crate) Arc<SyncProtocolAdapter>);

impl ConversationSettingsSyncTask {
    pub fn new(handler: Arc<SyncProtocolAdapter>) -> Self {
        Self(handler)
    }
}

impl SyncTask for ConversationSettingsSyncTask {
    fn id(&self) -> &'static str {
        "conversation_user_settings"
    }
    fn mode(&self) -> SyncMode {
        SyncMode::Background
    }
    fn weight(&self) -> u32 {
        4
    }
    fn failure_policy(&self) -> SyncFailurePolicy {
        SyncFailurePolicy::Continue
    }
    fn execute(
        &self,
        ctx: SyncContext,
    ) -> Pin<Box<dyn std::future::Future<Output = SyncResult<SyncTaskResult>> + Send>> {
        let handler = self.0.clone();
        Box::pin(async move {
            debug!(task = "conversation_user_settings", "sync phase start");
            ctx.report_progress("syncing conversation settings");
            // 共享快照：与同 phase 其他任务复用一次 list 查询。
            let list = ctx.conversations_snapshot().await?;
            let mut pushed = 0usize;
            for conversation in list.iter() {
                if !is_settings_dirty(conversation) {
                    continue;
                }
                if let Err(error) = handler
                    .push_conversation_user_settings_from_local(
                        &conversation.conversation_id,
                        0,
                        conversation,
                    )
                    .await
                {
                    warn!(
                        conversation_id = %conversation.conversation_id,
                        %error,
                        "replaying dirty conversation settings failed; will retry on next sync"
                    );
                    continue;
                }
                pushed = pushed.saturating_add(1);
            }
            let pending_clears =
                ConversationLocalLifecycle::pending_tombstone_clears(ctx.store.cursors.as_ref())
                    .await
                    .unwrap_or_default();
            for (conversation_id, cutoff) in pending_clears {
                if cutoff == 0 {
                    continue;
                }
                match handler
                    .push_conversation_user_settings(
                        &conversation_id,
                        0,
                        ConversationUserSettingsPatch {
                            clear_history_through_seq: Some(cutoff),
                            ..Default::default()
                        },
                    )
                    .await
                {
                    Ok(()) => {
                        let _ = ConversationLocalLifecycle::clear_pending_tombstone_clear(
                            ctx.store.cursors.as_ref(),
                            &conversation_id,
                            cutoff,
                        )
                        .await;
                        pushed = pushed.saturating_add(1);
                    }
                    Err(error) => {
                        warn!(
                            conversation_id = %conversation_id,
                            cutoff,
                            %error,
                            "replaying deleted conversation history cutoff failed; will retry"
                        );
                    }
                }
            }
            debug!(
                task = "conversation_user_settings",
                pushed, "sync phase done"
            );
            Ok(SyncTaskResult::ok())
        })
    }
}
