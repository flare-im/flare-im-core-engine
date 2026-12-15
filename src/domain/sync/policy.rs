use crate::domain::sync::model::{SyncReason, event::EventType};
use crate::domain::{
    Conversation, ConversationCursorSelection, CriticalEventQueryPlan, DeleteVisibilityDecision,
    sync_visibility_floor,
};

pub struct SyncPolicy;

impl SyncPolicy {
    /// 首屏加少量余量。消息调度与带缓存启动的关键事件校准共用同一活跃窗口。
    pub(crate) fn recently_active_conversations(
        conversations: &[Conversation],
    ) -> Vec<&Conversation> {
        const RECENCY_WINDOW: usize = 20;
        let mut recent: Vec<_> = conversations.iter().collect();
        recent.sort_by_key(|row| std::cmp::Reverse(row.last_message_at.unwrap_or(0)));
        recent.truncate(RECENCY_WINDOW);
        recent
    }

    pub(crate) fn should_query_critical_events(
        conversation: &Conversation,
        checked_through: u64,
        reason: SyncReason,
    ) -> bool {
        // A recall or edit can follow the latest message without changing the
        // list delta. Recheck cached previews on startup from the event cursor.
        !watermark_provably_clean(conversation.max_seq, checked_through)
            || (reason == SyncReason::WarmStartupCalibration
                && conversation.max_seq > sync_visibility_floor(conversation)
                && conversation
                    .last_message_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty()))
    }

    pub fn critical_event_query_plan() -> CriticalEventQueryPlan {
        CriticalEventQueryPlan {
            event_types: vec![
                EventType::EventMessageRecall,
                EventType::EventMessageEdit,
                EventType::EventMessageDelete,
                EventType::EventMessageRetentionScheduled,
                EventType::EventMessageRetentionExpired,
                EventType::EventMessageRetentionPurged,
                EventType::EventReaction,
                EventType::EventPin,
                EventType::EventUnpin,
                EventType::EventMark,
                EventType::EventUnmark,
                // 插件实体共享状态：离线期间别人投的票、接龙条目，重连后靠它收敛。
                EventType::EventMessagePluginState,
            ],
        }
    }

    pub fn evaluate_delete_visibility(
        user_id: &str,
        scope: i32,
        target_user_id: Option<&str>,
    ) -> DeleteVisibilityDecision {
        if scope != 1 {
            return DeleteVisibilityDecision {
                apply_to_current_user: true,
            };
        }
        let target_user_id = target_user_id.unwrap_or_default();
        if target_user_id.is_empty() {
            return DeleteVisibilityDecision {
                apply_to_current_user: true,
            };
        }
        DeleteVisibilityDecision {
            apply_to_current_user: !user_id.is_empty() && user_id == target_user_id,
        }
    }

    pub fn select_conversation_cursor_ms(
        local_cursor_ms: Option<u64>,
        remote_cursor_ms: Option<u64>,
        local_conversation_count: usize,
    ) -> ConversationCursorSelection {
        if local_conversation_count == 0 || local_cursor_ms.is_none() {
            return ConversationCursorSelection {
                selected_cursor_ms: None,
                drop_local_incremental_cursor: false,
                force_full_sync: true,
            };
        }

        // The remote watermark is shared across devices. Its absence still
        // requires a snapshot, but its value cannot prove local application.
        ConversationCursorSelection {
            selected_cursor_ms: remote_cursor_ms.and(local_cursor_ms),
            drop_local_incremental_cursor: remote_cursor_ms.is_none(),
            force_full_sync: false,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/sync/policy/tests.rs"]
mod tests;

/// 摘要的消息序号已追平。零表示未知，操作事件可能另有更高的序号。
pub fn watermark_provably_clean(watermark: u64, checked_through: u64) -> bool {
    watermark > 0 && watermark <= checked_through
}
