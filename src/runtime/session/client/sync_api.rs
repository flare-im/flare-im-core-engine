use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::CoreSdkError;
use crate::application::commands::sync::tasks::conversation_summary_sync::ConversationSummarySync;
use crate::application::queries::conversation::reads::ConversationQueries;
use crate::domain::sync::model::SyncRunContext;
use crate::domain::{
    BootstrapHomeTimelineRequest, ConversationHistoryBackfillResponse, ConversationVersion,
    StartupHomeSyncRequest, StartupHomeSyncResponse, SyncConversationSummariesRequest,
    SyncConversationSummariesResponse, TimelineSyncState,
};
use crate::error::{ErrorCode, Result};

use super::{ClientRuntime, spawn_im_background};

const DEFAULT_HISTORY_BACKFILL_LIMIT: i32 = 500;
const MAX_HISTORY_BACKFILL_LIMIT: i32 = 1000;
const DEFAULT_HISTORY_BACKFILL_MAX_PAGES: u32 = 128;
const MAX_HISTORY_BACKFILL_MAX_PAGES: u32 = 512;
const DEFAULT_STARTUP_BACKFILL_MAX_CONVERSATIONS: u32 = 100;
const MAX_STARTUP_BACKFILL_MAX_CONVERSATIONS: u32 = 500;

fn normalize_history_backfill_limit(limit: i32) -> i32 {
    let limit = if limit <= 0 {
        DEFAULT_HISTORY_BACKFILL_LIMIT
    } else {
        limit
    };
    limit.clamp(1, MAX_HISTORY_BACKFILL_LIMIT)
}

fn normalize_history_backfill_max_pages(max_pages: u32) -> u32 {
    if max_pages == 0 {
        DEFAULT_HISTORY_BACKFILL_MAX_PAGES
    } else {
        max_pages.min(MAX_HISTORY_BACKFILL_MAX_PAGES)
    }
}

fn normalize_startup_home_sync_request(
    mut request: StartupHomeSyncRequest,
) -> StartupHomeSyncRequest {
    request.conversation_limit =
        crate::domain::normalized_conversation_limit(request.conversation_limit);
    request.history_backfill_limit =
        normalize_history_backfill_limit(request.history_backfill_limit);
    request.history_backfill_max_pages_per_conversation =
        normalize_history_backfill_max_pages(request.history_backfill_max_pages_per_conversation);
    request.history_backfill_max_conversations = if request.history_backfill_max_conversations == 0
    {
        DEFAULT_STARTUP_BACKFILL_MAX_CONVERSATIONS
    } else {
        request
            .history_backfill_max_conversations
            .min(MAX_STARTUP_BACKFILL_MAX_CONVERSATIONS)
    };
    request
}

impl ClientRuntime {
    /// Bootstrap the first usable home screen from local projections, then let core-owned
    /// background convergence close any sync gaps.
    ///
    /// This method is the shared cold/hot-start path for all platform SDKs. It does not
    /// wait for full historical backfill before returning the first home snapshot.
    #[tracing::instrument(skip(self, request), fields(conversation_limit = request.conversation_limit))]
    pub(crate) async fn prepare_home_projection(
        &self,
        request: StartupHomeSyncRequest,
    ) -> Result<StartupHomeSyncResponse> {
        let request = normalize_startup_home_sync_request(request);
        let generation = self.session_generation_snapshot();
        self.in_session_generation(generation, self.bootstrap_home_for(generation, request))
            .await
    }

    async fn bootstrap_home_for(
        &self,
        generation: u64,
        request: StartupHomeSyncRequest,
    ) -> Result<StartupHomeSyncResponse> {
        let (conversation, gate) = {
            let current = self.device.inner.read().await;
            if current.session_generation != generation || !self.inner_session_active(&current) {
                return Err(Self::not_connected());
            }
            let engine = current.engine.as_ref().ok_or_else(Self::not_connected)?;
            let conversation = self
                .connected_apis_from_inner(&current)?
                .conversation_queries
                .clone();
            (conversation, engine.startup_convergence.clone())
        };
        let query = || BootstrapHomeTimelineRequest {
            conversation_limit: request.conversation_limit,
        };
        let mut snapshot = conversation.bootstrap_home(query()).await?;
        let served_from_local = !snapshot.conversations.is_empty();
        let mut cold_sync_performed = false;
        let mut degraded_reason = None;

        if !served_from_local {
            match self.sync_conversation_summaries_for(generation).await {
                Ok(()) => {
                    cold_sync_performed = true;
                    snapshot = conversation.bootstrap_home(query()).await?;
                    snapshot.sync_state = TimelineSyncState::Synced;
                }
                Err(error) => {
                    snapshot.sync_state = TimelineSyncState::Partial;
                    degraded_reason = Some(error.to_string());
                    tracing::warn!(
                        error = %error,
                        "startup home cold summary sync failed; returning local snapshot"
                    );
                }
            }
        }

        let background_convergence_started =
            self.spawn_startup_home_convergence(request, generation, conversation, gate);

        Ok(StartupHomeSyncResponse {
            snapshot,
            served_from_local,
            cold_sync_performed,
            background_convergence_started,
            degraded_reason,
        })
    }

    fn spawn_startup_home_convergence(
        &self,
        request: StartupHomeSyncRequest,
        generation: u64,
        conversation: ConversationQueries,
        gate: Arc<AtomicBool>,
    ) -> bool {
        if !request.start_background_convergence {
            return false;
        }
        if gate
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }

        let client = self.downgrade();
        spawn_im_background(async move {
            if let Some(client) = client.upgrade() {
                let _ = client
                    .in_session_generation(generation, async {
                        client
                            .run_startup_home_convergence(request, generation, conversation)
                            .await;
                        Ok(())
                    })
                    .await;
            }
            gate.store(false, Ordering::Release);
        });
        true
    }

    async fn run_startup_home_convergence(
        &self,
        request: StartupHomeSyncRequest,
        generation: u64,
        conversation_api: ConversationQueries,
    ) {
        if !self.is_generation_current(generation).await {
            return;
        }
        if let Err(error) = self.sync_foreground_convergence_silent(generation).await {
            tracing::debug!(
                session_generation = generation,
                error = %error,
                "startup foreground convergence failed"
            );
        }
        if !request.backfill_visible_histories || !self.is_generation_current(generation).await {
            return;
        }

        let conversations = match conversation_api.list_including_archived().await {
            Ok(conversations) => conversations.value,
            Err(error) => {
                tracing::debug!(session_generation = generation, %error, "startup history conversation list failed");
                return;
            }
        };

        for conversation in conversations
            .into_iter()
            .filter(|conversation| !conversation.conversation_id.trim().is_empty())
            .take(request.history_backfill_max_conversations as usize)
        {
            if !self.is_generation_current(generation).await {
                break;
            }
            if let Err(error) = self
                .backfill_history_for(
                    generation,
                    &conversation.conversation_id,
                    request.history_backfill_limit,
                    request.history_backfill_max_pages_per_conversation,
                )
                .await
            {
                tracing::debug!(
                    session_generation = generation,
                    conversation_id = %conversation.conversation_id,
                    error = %error,
                    "startup conversation history backfill failed"
                );
            }
        }
    }

    /// 触发指定会话的增量消息同步（从服务端拉取该会话最新数据）。
    #[tracing::instrument(skip(self), fields(conversation_id = %conversation_id))]
    pub(crate) async fn request_conversation_sync(&self, conversation_id: &str) -> Result<()> {
        let runner = self
            .with_engine_async(|e| e.session_sync_runner())
            .await?
            .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未配置同步"))?;
        runner.request_message_sync(conversation_id).await
    }

    /// 静默拉取会话列表摘要（多端补偿，不阻塞 UI）。
    pub(crate) async fn request_summary_sync(&self) -> Result<()> {
        let generation = self.session_generation_snapshot();
        self.in_session_generation(generation, self.sync_conversation_summaries_for(generation))
            .await
    }

    async fn sync_conversation_summaries_for(&self, generation: u64) -> Result<()> {
        let (sync, user) = self.summary_sync_for(generation).await?;
        sync.sync_conversation_summaries(&user, SyncRunContext::silent_multidevice_private_data())
            .await
    }

    pub(super) async fn summary_sync_for(
        &self,
        generation: u64,
    ) -> Result<(Arc<dyn ConversationSummarySync>, String)> {
        let current = self.device.inner.read().await;
        if current.session_generation != generation {
            return Err(Self::not_connected());
        }
        let user = current
            .current_user_id
            .clone()
            .ok_or_else(Self::not_connected)?;
        let sync = current
            .engine
            .as_ref()
            .and_then(|engine| engine.conversation_summary_sync())
            .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未配置同步"))?;
        Ok((sync, user))
    }

    /// 静默拉取会话列表摘要，并返回调用方缺失或版本落后的会话。
    pub(crate) async fn request_summary_versions(
        &self,
        request: SyncConversationSummariesRequest,
    ) -> Result<SyncConversationSummariesResponse> {
        let generation = self.session_generation_snapshot();
        self.in_session_generation(generation, async {
            let apis = self.read_active_apis().await?;
            if apis.session_generation() != generation {
                return Err(Self::not_connected());
            }
            self.sync_conversation_summaries_for(generation).await?;
            let conversations = apis.conversation_queries.list_stored().await?.value;
            let current_versions =
                conversations
                    .into_iter()
                    .map(|conversation| ConversationVersion {
                        conversation_id: conversation.conversation_id,
                        version: conversation.version,
                    });
            Ok(SyncConversationSummariesResponse::from_current_versions(
                &request.known_versions,
                current_versions,
            ))
        })
        .await
    }

    /// 打开会话时间线：升为前台，后续收敛优先补齐该会话（秒展示）。未连接时 no-op。
    /// 注意力仅为优先级 hint，非正确性关键——缺口修复保证最终完整。
    pub fn open_timeline(&self, conversation_id: &str) {
        let _ = self.with_engine(|engine| {
            engine
                .sync_manager()
                .attention()
                .open_timeline(conversation_id)
        });
    }

    /// 关闭会话时间线：若为当前前台则清空。未连接时 no-op。
    pub fn close_timeline(&self, conversation_id: &str) {
        let _ = self.with_engine(|engine| {
            engine
                .sync_manager()
                .attention()
                .close_timeline(conversation_id)
        });
    }

    /// 设置可见会话列表窗口（滑动时整窗替换）：这些会话在收敛中次于前台优先。未连接时 no-op。
    pub fn set_visible_conversations(&self, conversation_ids: &[String]) {
        let _ = self.with_engine(|engine| {
            engine
                .sync_manager()
                .attention()
                .set_visible(conversation_ids.iter().cloned())
        });
    }

    /// 按 task id 静默触发 Background 同步任务。
    pub async fn spawn_background_sync_tasks(&self, task_ids: &[&str]) -> Result<()> {
        let current = self.device.inner.read().await;
        let user = current
            .current_user_id
            .as_deref()
            .ok_or_else(Self::not_connected)?;
        let engine = current.engine.as_ref().ok_or_else(Self::not_connected)?;
        engine.sync_manager().spawn_background_tasks_by_ids(
            user,
            task_ids,
            engine.stores().clone(),
            engine.bus().clone(),
        );
        Ok(())
    }

    pub async fn sync_conversation_participants(
        &self,
        conversation_id: &str,
        limit: i32,
    ) -> Result<Vec<crate::domain::ConversationParticipant>> {
        let runner = self
            .with_engine_async(|e| e.session_sync_runner())
            .await?
            .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未配置同步"))?;
        runner
            .request_participants_sync(conversation_id, limit)
            .await
    }

    /// 从指定序列号开始拉取会话消息。
    ///
    /// `last_seq` 为客户端已知游标，`limit` 为单次请求上限。
    #[tracing::instrument(skip(self), fields(conversation_id = %conversation_id, last_seq, limit))]
    pub(crate) async fn request_messages_from(
        &self,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
    ) -> Result<()> {
        let runner = self
            .with_engine_async(|e| e.session_sync_runner())
            .await?
            .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未配置同步"))?;
        runner
            .request_message_sync_from_seq(conversation_id, last_seq, limit)
            .await
    }

    /// 将单个会话的服务端历史消息补齐到本地消息库。
    ///
    /// 从已证实区间的边界往旧补：接着最新消息的那一段区间从哪里开始，就以那里为 `before`
    /// 回填，每页之后按扩展后的区间接着补，直到到达起点、服务端说没有更早的或页数用完。
    /// 不从本地全局最旧一条往前补——那样会越过中间的缺口。没有任何区间时从会话已知的最新
    /// seq 之上开始。该方法不扩大当前 UI timeline view 的窗口，只复用同步协议写入本地 store，
    /// 适合登录后做跨端历史一致性补偿。
    #[tracing::instrument(skip(self), fields(conversation_id = %conversation_id, limit, max_pages))]
    pub(crate) async fn request_history_backfill(
        &self,
        conversation_id: &str,
        limit: i32,
        max_pages: u32,
    ) -> Result<ConversationHistoryBackfillResponse> {
        let generation = self.session_generation_snapshot();
        self.in_session_generation(
            generation,
            self.backfill_history_for(generation, conversation_id, limit, max_pages),
        )
        .await
    }

    async fn backfill_history_for(
        &self,
        generation: u64,
        conversation_id: &str,
        limit: i32,
        max_pages: u32,
    ) -> Result<ConversationHistoryBackfillResponse> {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversationId must not be empty",
            ));
        }

        let limit = normalize_history_backfill_limit(limit);
        let max_pages = normalize_history_backfill_max_pages(max_pages);
        let (runner, stores) = {
            let current = self.device.inner.read().await;
            if current.session_generation != generation || !self.inner_session_active(&current) {
                return Err(Self::not_connected());
            }
            let engine = current.engine.as_ref().ok_or_else(Self::not_connected)?;
            (engine.session_sync_runner(), engine.stores().clone())
        };
        let runner =
            runner.ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未配置同步"))?;

        let latest_sync_result = runner.request_message_sync(conversation_id).await;

        let oldest_before = stores
            .messages
            .oldest_conversation_seq(conversation_id)
            .await?
            .unwrap_or(0);
        if let Err(error) = latest_sync_result {
            let conversation = stores.conversations.get(conversation_id).await?;
            let expects_server_messages = conversation
                .as_ref()
                .map(|conversation| conversation.max_seq > conversation.visible_after_seq)
                .unwrap_or(false);
            if oldest_before == 0 && expects_server_messages {
                return Err(error);
            }
            tracing::warn!(
                conversation_id = %conversation_id,
                oldest_before,
                error = %error,
                "latest message sync failed before history backfill; continuing from local history"
            );
        }

        let mut boundary = history_backfill_boundary(&stores, conversation_id).await?;
        let mut pages_loaded = 0;
        let mut has_more = boundary > 1;

        while pages_loaded < max_pages && boundary > 1 {
            has_more = match runner
                .request_message_backfill_before_seq(conversation_id, boundary, limit)
                .await
            {
                Ok(has_more) => has_more,
                Err(error) => {
                    tracing::warn!(
                        conversation_id = %conversation_id,
                        boundary,
                        error = %error,
                        "history backfill page request failed; returning partial progress"
                    );
                    break;
                }
            };
            let next_boundary = history_backfill_boundary(&stores, conversation_id).await?;
            if next_boundary >= boundary {
                break;
            }
            pages_loaded += 1;
            boundary = next_boundary;

            if !has_more {
                break;
            }
        }

        let oldest_after = stores
            .messages
            .oldest_conversation_seq(conversation_id)
            .await?
            .unwrap_or(oldest_before);
        let completed = boundary <= 1 || !has_more;

        Ok(ConversationHistoryBackfillResponse {
            conversation_id: conversation_id.to_string(),
            pages_loaded,
            oldest_seq_before: oldest_before,
            oldest_seq_after: oldest_after,
            has_more,
            completed,
        })
    }

    /// 设置会话输入状态（typing/not typing）。
    pub async fn set_conversation_input_state(
        &self,
        conversation_id: &str,
        is_typing: bool,
    ) -> Result<()> {
        self.read_assembled_apis()
            .await?
            .message_commands
            .typing(conversation_id, is_typing)
            .await
    }
}

/// 历史补齐的 `before`：接着最新消息的那一段已证实区间（并入可见下限）的起点；
/// 为 1 表示已到会话起点。没有任何区间时取会话已知最新 seq 之上一位。
async fn history_backfill_boundary(
    stores: &crate::extension::storage::StoreProvider,
    conversation_id: &str,
) -> Result<u64> {
    let conversation = stores.conversations.get(conversation_id).await?;
    let floor = conversation
        .as_ref()
        .map(crate::domain::sync_visibility_floor)
        .unwrap_or(0);
    let coverage = stores
        .timeline_coverage
        .coverage(conversation_id)
        .await?
        .with_visibility_floor(floor);
    if let Some(latest) = coverage.latest_range()
        && latest.to > floor
    {
        return Ok(latest.from);
    }
    // 最新一页里可能先是待发送行（seq 为 0），取页内最大的 seq。
    let newest_local = stores
        .messages
        .get_by_conversation(conversation_id, 0, 16)
        .await?
        .iter()
        .map(|message| message.conversation_seq)
        .max()
        .unwrap_or(0);
    let max_seq = conversation
        .as_ref()
        .map(|conversation| conversation.max_seq)
        .unwrap_or(0);
    let newest = newest_local.max(max_seq);
    if newest <= floor {
        return Ok(1);
    }
    Ok(newest.saturating_add(1))
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/session/client/sync_api/history_backfill_tests.rs"]
mod history_backfill_tests;
