//! Stable session sync queries and progress reporting.

use std::pin::Pin;

/// 单会话消息同步与已读上报（由 application sync protocol adapter 实现，供 IMClient 使用）。
/// 会话列表全量同步由同步引擎内部触发，不通过本 trait 暴露。
pub trait SessionSyncRunner: Send + Sync {
    /// Refresh authoritative conversation visibility after a server history-clear hint.
    fn request_history_visibility_sync(
        &self,
        _user_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = crate::error::Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }

    fn request_message_sync(
        &self,
        conversation_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = crate::error::Result<()>> + Send + '_>>;
    fn request_message_sync_from_seq(
        &self,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
    ) -> Pin<Box<dyn std::future::Future<Output = crate::error::Result<()>> + Send + '_>>;
    fn request_message_backfill_before_seq(
        &self,
        _conversation_id: &str,
        _before_seq: u64,
        _limit: i32,
    ) -> Pin<Box<dyn std::future::Future<Output = crate::error::Result<bool>> + Send + '_>> {
        Box::pin(async { Ok(false) })
    }
    /// 取 `after_seq` 之后的一页并写入它证明的区间，不推进同步游标（围绕某条消息打开时间线用）。
    /// 返回服务端是否还有更新的。
    fn request_message_page_after_seq_detached(
        &self,
        _conversation_id: &str,
        _after_seq: u64,
        _limit: i32,
    ) -> Pin<Box<dyn std::future::Future<Output = crate::error::Result<bool>> + Send + '_>> {
        Box::pin(async { Ok(false) })
    }
    fn send_read_ack(
        &self,
        conversation_id: &str,
        read_seq: u64,
    ) -> Pin<Box<dyn std::future::Future<Output = crate::error::Result<()>> + Send + '_>>;
    fn request_participants_sync(
        &self,
        conversation_id: &str,
        limit: i32,
    ) -> Pin<
        Box<
            dyn std::future::Future<
                    Output = crate::error::Result<Vec<crate::domain::ConversationParticipant>>,
                > + Send
                + '_,
        >,
    >;
}

/// 进度上报器：任务与引擎内部用于上报「当前任务描述」与「权重完成」
///
/// 实现由 [crate::domain::sync::orchestrator] 提供，内部更新 [SyncProgress] 并发布 [SdkEvent::SyncProgress]。
pub trait SyncProgressReporter: Send + Sync {
    /// 更新当前任务描述（如 "Contacts syncing..."）
    fn report_current(&self, current_task: String);
    /// 上报本任务完成的权重（累加到 completed_weight）
    fn report_weight_completed(&self, task_id: &str, weight: u32, detail: String);
}
