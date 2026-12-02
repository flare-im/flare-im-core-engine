//! 消息同步任务（Background）：按会话列表 diff 出变化会话，按注意力排序后批量拉取消息。
//! 构造时注入 [SyncProtocolAdapter]，在 execute 内直接调用。

use std::pin::Pin;
use std::sync::Arc;

use tracing::debug;

use super::super::SyncProtocolAdapter;
use crate::domain::sync::model::{
    AttentionState, ConvergencePriority, ConvergenceTarget, SyncFailurePolicy, SyncMode,
    SyncTaskResult,
};
use crate::extension::sync::{SyncContext, SyncResult, SyncTask};
use crate::runtime::sync::driver::ConvergenceDriver;
use crate::runtime::sync::scheduler::{AttentionRegistry, ConvergenceScheduler};

pub struct MessagesSyncTask {
    pub(crate) handler: Arc<SyncProtocolAdapter>,
    max_sync_concurrency: usize,
    attention: AttentionRegistry,
}
const DEFAULT_SYNC_CONCURRENCY: usize = 4;
const MULTI_CONVERSATION_BATCH_MULTIPLIER: usize = 16;
// ExecuteSync accepts at most 100 conversation IDs per MultiConversation request.
// Concurrency is a local scheduling budget, never permission to exceed that wire bound.
const MAX_MULTI_CONVERSATION_BATCH_SIZE: usize = 100;

impl MessagesSyncTask {
    pub fn new(handler: Arc<SyncProtocolAdapter>, attention: AttentionRegistry) -> Self {
        Self::with_max_sync_concurrency(handler, DEFAULT_SYNC_CONCURRENCY, attention)
    }

    pub fn with_max_sync_concurrency(
        handler: Arc<SyncProtocolAdapter>,
        max_sync_concurrency: usize,
        attention: AttentionRegistry,
    ) -> Self {
        Self {
            handler,
            max_sync_concurrency: Self::normalize_max_sync_concurrency(max_sync_concurrency),
            attention,
        }
    }

    pub(crate) fn normalize_max_sync_concurrency(value: usize) -> usize {
        value.max(1)
    }
}

fn multi_conversation_batch_size(max_sync_concurrency: usize) -> usize {
    // Keep default/mobile budgets, but high custom budgets must not generate rejected
    // batches. Saturation handles usize::MAX without overflow before enforcing the cap.
    max_sync_concurrency
        .saturating_mul(MULTI_CONVERSATION_BATCH_MULTIPLIER)
        .clamp(1, MAX_MULTI_CONVERSATION_BATCH_SIZE)
}

/// I9 自适应预算：后台/锁屏时批大小与每会话页大小减半（让电/让带宽），前台全速。
fn adaptive_sync_budget(
    app_in_background: bool,
    batch_size: usize,
    page_limit: i32,
) -> (usize, i32) {
    if app_in_background {
        ((batch_size / 2).max(1), (page_limit / 2).max(1))
    } else {
        (batch_size, page_limit)
    }
}

/// I8 批间重排 + P0 抢占：每批开始前按**最新**注意力重排剩余目标——用户批中途切会话，
/// 新前台下一批即优先且**单飞**（最小 RTT 到屏）；其余按有界批大小取。
fn next_batch_plan(
    remaining: &mut Vec<String>,
    attention: &AttentionState,
    batch_size: usize,
) -> Vec<String> {
    if remaining.is_empty() {
        return Vec::new();
    }
    remaining.sort_by_cached_key(|id| attention.priority_for_conversation(id));
    let head_is_foreground =
        attention.priority_for_conversation(&remaining[0]) == ConvergencePriority::P0Foreground;
    let take = if head_is_foreground {
        1
    } else {
        batch_size.max(1).min(remaining.len())
    };
    remaining.drain(..take).collect()
}

impl SyncTask for MessagesSyncTask {
    fn id(&self) -> &'static str {
        "messages"
    }
    fn mode(&self) -> SyncMode {
        // 会话快照先完成，消息再做分页补齐，避免 Init 阶段并行导致空会话列表。
        SyncMode::Background
    }
    fn weight(&self) -> u32 {
        20
    }
    fn failure_policy(&self) -> SyncFailurePolicy {
        SyncFailurePolicy::Continue
    }
    fn execute(
        &self,
        ctx: SyncContext,
    ) -> Pin<Box<dyn std::future::Future<Output = SyncResult<SyncTaskResult>> + Send>> {
        let handler = self.handler.clone();
        let max_sync_concurrency = self.max_sync_concurrency;
        let attention_registry = self.attention.clone();
        let attention_snapshot = self.attention.snapshot();
        Box::pin(async move {
            debug!(task = "messages", "sync phase: messages start");
            ctx.report_progress("syncing messages");
            let user_id = ctx.user_id.clone();
            let run = ctx.run.clone();
            // 共享快照：与同 phase 的 read_states/settings/key_events 复用一次 list 查询。
            let list = ctx.conversations_snapshot().await?;
            let total = list.len();

            // 只补齐"变化"的会话：仅在 server 最新 seq(max_seq) 明确 ≤ 本地已同步游标 时跳过
            // （可证明已最新）；其余（含 max_seq 未知=0）一律收敛——保守，绝不欠拉。
            // 用引擎共享注意力快照播种：用户正看/可见的会话优先补齐（前台优先）。
            let mut scheduler =
                ConvergenceScheduler::with_attention(total.max(1), attention_snapshot);

            let recent_ids = recently_active_conversations(&list);
            // 本轮 recency 标记：播种调度器 + 每批快照复用（两处同一定义）。
            let seed_recency = |attention: &mut AttentionState| {
                for conversation_id in &recent_ids {
                    attention.mark_recent(conversation_id.clone());
                }
            };
            seed_recency(scheduler.attention_mut());

            let skipped =
                enqueue_changed_conversations(&ctx, &user_id, &list, &mut scheduler).await;

            let enqueued = scheduler.pending_len();
            let mut remaining: Vec<String> =
                ConvergenceDriver::drain_ordered_targets(&mut scheduler)
                    .into_iter()
                    .filter_map(|target| match target {
                        ConvergenceTarget::Conversation(id) => Some(id),
                        ConvergenceTarget::Global => None,
                    })
                    .collect();
            let batch_size = multi_conversation_batch_size(max_sync_concurrency);
            let mut converged = 0usize;
            let mut failed = 0usize;
            let mut pages = 0usize;
            let mut decoded_items = 0usize;
            while !remaining.is_empty() {
                // I8：每批开始前重读共享注意力（合并本轮 recency 标记）——
                // 用户批中途打开新会话，下一批立即优先该会话（P0 单飞抢占）。
                let mut attention = attention_registry.snapshot();
                seed_recency(&mut attention);
                // I9：后台态降配（批/页减半）；随注意力快照逐批生效，回前台下一批即恢复全速。
                let (effective_batch_size, page_limit) = adaptive_sync_budget(
                    attention.app_in_background(),
                    batch_size,
                    crate::domain::DEFAULT_SYNC_LIMIT,
                );
                let batch = next_batch_plan(&mut remaining, &attention, effective_batch_size);
                if batch.is_empty() {
                    break;
                }
                match handler
                    .sync_multi_conversations_with_context(&batch, run.clone(), page_limit)
                    .await
                {
                    Ok(report) => {
                        converged = converged.saturating_add(report.applied_conversations);
                        failed = failed.saturating_add(report.failed_conversations);
                        pages = pages.saturating_add(report.pages);
                        decoded_items = decoded_items.saturating_add(report.decoded_items);
                    }
                    Err(error) => {
                        failed = failed.saturating_add(batch.len());
                        tracing::warn!(
                            conversations = batch.len(),
                            error = %error,
                            "批量消息收敛失败，等待后续同步重试"
                        );
                    }
                }
            }
            debug!(
                task = "messages",
                total,
                skipped,
                enqueued,
                converged,
                failed,
                pages,
                decoded_items,
                "sync phase: messages result (changed-only, attention-ordered, batched)"
            );
            debug!(task = "messages", "sync phase: messages done");
            Ok(SyncTaskResult::ok())
        })
    }
}

async fn enqueue_changed_conversations(
    ctx: &SyncContext,
    user_id: &str,
    conversations: &[crate::domain::Conversation],
    scheduler: &mut ConvergenceScheduler,
) -> usize {
    // 一次批量读全部游标（I7 同款批量优于 N+1；WASM/IndexedDB 上逐会话读=每会话一次桥往返）。
    // 批量失败 → 空表 → 全部视为待收敛（保守，绝不欠拉）。
    let conversation_ids: Vec<String> = conversations
        .iter()
        .map(|conversation| conversation.conversation_id.clone())
        .collect();
    let cursor_map = ctx
        .store
        .cursors
        .get_conversation_cursors(user_id, &conversation_ids)
        .await
        .unwrap_or_default();

    let mut skipped = 0usize;
    for conversation in conversations {
        let cursor_seq = cursor_map
            .get(&conversation.conversation_id)
            .map(|cursor| cursor.last_seq)
            .unwrap_or(0);
        if crate::domain::sync::policy::watermark_provably_clean(conversation.max_seq, cursor_seq) {
            skipped += 1;
            continue;
        }
        scheduler.enqueue(ConvergenceTarget::Conversation(
            conversation.conversation_id.clone(),
        ));
    }
    skipped
}

fn recently_active_conversations(conversations: &[crate::domain::Conversation]) -> Vec<String> {
    // 近期活跃(按 last_message_at)标为 P2：即便无 app 注意力信号，最近的会话也先补齐（秒展示）。
    const RECENCY_WINDOW: usize = 20;
    let mut by_recency: Vec<&crate::domain::Conversation> = conversations.iter().collect();
    by_recency.sort_by(|a, b| {
        b.last_message_at
            .unwrap_or(0)
            .cmp(&a.last_message_at.unwrap_or(0))
    });
    by_recency
        .into_iter()
        .take(RECENCY_WINDOW)
        .map(|conversation| conversation.conversation_id.clone())
        .collect()
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/sync/tasks/messages/tests.rs"]
mod tests;
