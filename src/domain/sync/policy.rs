use crate::domain::sync::model::event::EventType;
use crate::domain::{
    ConversationCursorSelection, CriticalEventQueryPlan, DeleteVisibilityDecision,
};

pub struct SyncPolicy;

impl SyncPolicy {
    pub fn critical_event_query_plan() -> CriticalEventQueryPlan {
        CriticalEventQueryPlan {
            event_types: vec![
                EventType::EventMessageRecall as i32,
                EventType::EventMessageEdit as i32,
                EventType::EventMessageDelete as i32,
                EventType::EventMessageRetentionScheduled as i32,
                EventType::EventMessageRetentionExpired as i32,
                EventType::EventMessageRetentionPurged as i32,
                EventType::EventReaction as i32,
                EventType::EventPin as i32,
                EventType::EventUnpin as i32,
                EventType::EventMark as i32,
                EventType::EventUnmark as i32,
                // 插件实体共享状态：离线期间别人投的票、接龙条目，重连后靠它收敛。
                EventType::EventMessagePluginState as i32,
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
        if local_conversation_count == 0 {
            return ConversationCursorSelection {
                selected_cursor_ms: None,
                drop_local_incremental_cursor: false,
                force_full_sync: true,
            };
        }

        match (local_cursor_ms, remote_cursor_ms) {
            (Some(local), Some(remote)) => ConversationCursorSelection {
                selected_cursor_ms: Some(local.max(remote)),
                drop_local_incremental_cursor: false,
                force_full_sync: false,
            },
            (Some(_), None) => ConversationCursorSelection {
                selected_cursor_ms: None,
                drop_local_incremental_cursor: true,
                force_full_sync: false,
            },
            (None, Some(remote)) => ConversationCursorSelection {
                selected_cursor_ms: Some(remote),
                drop_local_incremental_cursor: false,
                force_full_sync: false,
            },
            (None, None) => ConversationCursorSelection {
                selected_cursor_ms: None,
                drop_local_incremental_cursor: false,
                force_full_sync: false,
            },
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/sync/policy/tests.rs"]
mod tests;

/// changed-only 跳过判据（I4）：服务端水位（本轮刚与服务端对齐的摘要 max_seq）未超过
/// 已检查/已同步位点 ⇒ 位点之后可证明无新内容，跳过该会话的拉取。
/// 水位未知(0)保守照拉——绝不欠拉。消息任务与关键事件回放共用同一规则。
pub fn watermark_provably_clean(watermark: u64, checked_through: u64) -> bool {
    watermark > 0 && watermark <= checked_through
}
