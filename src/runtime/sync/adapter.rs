//! 同步协议处理：会话列表、单会话消息、已读上报及响应落库。
//! 与 flare-proto 对齐：上行 Ack(ReadAck)、Sync；下行 SyncRes。

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};

use flare_proto::common::{
    Ack, ConversationParticipantsSync, ConversationSyncSlice, ConversationUserSettingsSync,
    EnsureConversationSync, GetSyncCursorSync, MultiDeviceCursor, QueryEventsSync, ReadAck,
    SingleConversationSyncRes, SyncRes, UpdateSyncCursorSync, ack::Payload as AckPayload,
    sync_res::Payload as SyncResPayload,
};
use tokio::sync::Mutex as AsyncMutex;

use super::{SyncRequestUseCase, SyncResponseHandler};
use crate::application::commands::EventDeduper;
use crate::application::commands::notification::NotificationInboundPipeline;
use crate::application::commands::sync::tasks::conversation_settings_sync::{
    ConversationSettingsSync, ConversationUserSettingsPatch,
};
use crate::application::commands::sync::tasks::conversation_summary_sync::ConversationSummarySync;
use crate::application::commands::{SyncApplyUseCase, local_message_sync_start_seq};
use crate::domain::ReliableSendQueuePort;
use crate::domain::notification::port::InboundDelivery;
use crate::domain::sync::model::SyncRunContext;
use crate::domain::sync::policy::watermark_provably_clean;
use crate::domain::sync::port::SessionSyncRunner;
use crate::domain::sync::{ConversationsPage, SnapshotRow, SyncPage};
use crate::domain::{
    CONVERSATION_CURSOR_KEY, CRITICAL_EVENT_CURSOR_KEY, DEFAULT_SYNC_LIMIT, ReadPosition,
    SyncPolicy,
};
use crate::domain::{
    SyncFsm, SyncState, SyncTransition, apply_remote_settings_version, set_notify_all,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{EventBus, SdkEvent, SyncNotify};
use crate::extension::metrics::{MetricLabel, MetricsRecorder};
use crate::extension::storage::StoreProvider;
use crate::infrastructure::protocol::PacketSender;
use crate::runtime::executor::now_millis;

#[derive(Debug, Clone, Default)]
struct QueryEventsReqV1 {
    conversation_id: String,
    after_seq: u64,
    before_seq: u64,
    limit: i32,
    event_types: Vec<i32>,
    include_deleted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MultiConversationCatchUpReport {
    pub requested_conversations: usize,
    pub applied_conversations: usize,
    pub failed_conversations: usize,
    pub pages: usize,
    pub decoded_items: usize,
}

/// I2 gap-too-large：服务端明示增量不可回放（快照重拉/会话重同步）时，客户端必须放弃
/// 增量回放切快照，否则要么欠拉（静默丢更新）要么无界重放。
fn snapshot_cutover_required(
    stale: Option<&flare_proto::common::SyncStaleContext>,
    hints: Option<&flare_proto::common::SyncSessionHints>,
) -> bool {
    const REFETCH: i32 = flare_proto::common::SyncRecoveryHint::RefetchSnapshot as i32;
    const RESYNC: i32 = flare_proto::common::SyncRecoveryHint::ResyncConversation as i32;
    stale
        .map(|context| {
            context.recommended_action == REFETCH || context.recommended_action == RESYNC
        })
        .unwrap_or(false)
        || hints
            .map(|hints| hints.recovery_hint == REFETCH || hints.recovery_hint == RESYNC)
            .unwrap_or(false)
}

/// 服务端快照/列表游标形如 `millis|conversation_id`（分页）或纯 `millis`（水位回显）。
/// 客户端持久化的是 u64 毫秒水位——取 `|` 前的 ms 部分。
/// 旧实现 `parse::<u64>()` 对 `ms|cid` 必然得 0 → 列表游标永不前进 → 每次热启/重连全量拉列表。
fn snapshot_cursor_watermark_ms(cursor: &str) -> u64 {
    let ms_part = cursor.split_once('|').map(|(ms, _)| ms).unwrap_or(cursor);
    ms_part.trim().parse::<u64>().unwrap_or_default()
}

/// slice 按值转换（items 含整页消息 payload，move 而非 clone——批量 catch-up 热路径）。
fn single_response_from_multi_slice(slice: ConversationSyncSlice) -> SingleConversationSyncRes {
    SingleConversationSyncRes {
        conversation_id: slice.conversation_id,
        items: slice.items,
        max_conversation_seq: slice.max_conversation_seq,
        next_cursor: slice.next_cursor,
        has_more: slice.has_more,
        hints: None,
        stale: None,
    }
}

fn build_read_ack(device_id: &str, conversation_id: &str, read_seq: u64) -> Ack {
    let ack_id = format!("read:{}:{}", conversation_id, read_seq);
    Ack {
        ack_id: Some(ack_id.clone()),
        ack_at: Some(now_millis() as i64),
        payload: Some(AckPayload::Read(ReadAck {
            conversation_id: conversation_id.to_string(),
            read_seq,
            device_id: non_empty(device_id),
            ack_id: Some(ack_id),
        })),
    }
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Retry only temporary request/transport failures. Authorization and business refusals
/// require a caller/session/state change, not another identical request. GeneralError is
/// retained in the bounded legacy transport path: older DATA error envelopes and frame
/// send failures do not carry a distinguishable typed code. Never infer denial from text.
fn sync_request_can_retry(error: &CoreSdkError) -> bool {
    if let CoreSdkError::Localized {
        params: Some(params),
        ..
    } = error
        && let Some(code) = params
            .get(PacketSender::SYNC_REMOTE_ERROR_CODE_PARAM)
            .and_then(|code| code.parse::<i32>().ok())
            .and_then(|code| flare_proto::common::ErrorCode::try_from(code).ok())
    {
        // Unlike the legacy GeneralError transport fallback, a numeric envelope is an
        // explicit server result. In particular ALREADY_EXISTS/CONFLICT/CANCELLED must
        // not be reissued merely because the SDK maps their display category to general.
        return matches!(
            code,
            flare_proto::common::ErrorCode::ResourceExhausted
                | flare_proto::common::ErrorCode::RateLimited
                | flare_proto::common::ErrorCode::SlowDown
                | flare_proto::common::ErrorCode::NeedsRetry
                | flare_proto::common::ErrorCode::Timeout
                | flare_proto::common::ErrorCode::Unavailable
        );
    }
    error.is_retryable()
        || matches!(
            error.code(),
            Some(
                ErrorCode::ConnectionFailed
                    | ErrorCode::ConnectionRefused
                    | ErrorCode::ConnectionLimitExceeded
                    | ErrorCode::NotConnected
                    | ErrorCode::ConnectionReconnecting
                    | ErrorCode::NetworkError
                    | ErrorCode::NetworkUnreachable
                    | ErrorCode::OperationTimeout
                    | ErrorCode::MessageRateLimitExceeded
                    | ErrorCode::GeneralError
                    | ErrorCode::UnknownError
            )
        )
        || matches!(error, CoreSdkError::Io(_))
}

/// The production request boundary; a double can exercise retries without opening a socket.
/// Preserve the complete last error (including code/reason/details) instead of synthesizing
/// GeneralError on exhaustion, so timeout can never become an authorization result.
async fn request_sync_page_with_retry<F, Fut>(
    conversation_id: &str,
    mut request: F,
) -> Result<SyncRes>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<SyncRes>>,
{
    const MAX_ATTEMPTS: u8 = 3;
    for attempt in 1..=MAX_ATTEMPTS {
        match request().await {
            Ok(response) => return Ok(response),
            Err(error) => {
                let retry = attempt < MAX_ATTEMPTS && sync_request_can_retry(&error);
                tracing::warn!(
                    conversation_id = %conversation_id,
                    attempt,
                    retry,
                    error = %error,
                    "message sync request failed"
                );
                if !retry {
                    return Err(error);
                }
            }
        }
    }
    unreachable!("the last failed attempt returns its original error")
}

pub struct SyncProtocolAdapter {
    sender: Arc<PacketSender>,
    stores: StoreProvider,
    bus: EventBus,
    sync_state: Mutex<SyncState>,
    active_user_id: AsyncMutex<String>,
    sync_apply_use_case: SyncApplyUseCase,
    sync_request_use_case: SyncRequestUseCase,
    /// 远端游标合并冲刷：热路径只进 map（按会话取 max 合并），后台去抖批量推送。
    remote_cursor_flush: Arc<RemoteCursorFlushState>,
    /// 冲刷 worker 只启动一次（builder 装载；未装载时热路径退化为内联推送，语义等价）。
    remote_cursor_worker: OnceLock<()>,
    /// Arc 自引用（builder Arc 化后随冲刷 worker 一并装载）：冷启 bundle 余页后台续拉用。
    self_weak: OnceLock<std::sync::Weak<Self>>,
    /// 冷启 bundle 续拉单飞：避免续拉未完成期间的再次冷入口重复整套后台拉取。
    cold_bundle_continuation_in_flight: std::sync::atomic::AtomicBool,
    metrics: MetricsRecorder,
}

/// 远端游标推送是 advisory（多端/新设备的引导提示，服务端单调合并）——
/// 无需在 catch-up 热路径逐会话同步等待。合并=同会话取最大 seq；去抖=批量窗口一次推。
#[derive(Default)]
struct RemoteCursorFlushState {
    pending: AsyncMutex<HashMap<String, u64>>,
    notify: tokio::sync::Notify,
}

impl SyncProtocolAdapter {
    async fn get_remote_cursor_seq(
        &self,
        _user_id: &str,
        conversation_id: &str,
    ) -> Result<Option<u64>> {
        let resp = self
            .sync_request_use_case
            .request_get_cursor(GetSyncCursorSync {
                device_id: self.sync_request_use_case.device_id().to_string(),
                conversation_id: conversation_id.to_string(),
                ..Default::default()
            })
            .await?;
        let Some(SyncResPayload::GetSyncCursor(res)) = resp.payload else {
            return Ok(None);
        };
        // 编排器 GetSyncCursor 在缓存未命中时返回 cursor=None。若当成 0 再与本地取 max，
        // 会误用本地 SQLite 里陈旧的毫秒游标做增量过滤，导致会话列表永远为空（conversation 侧 bootstrap 实际有数据）。
        let Some(parsed) = res.cursor else {
            return Ok(None);
        };
        Ok(Some(parsed.last_conversation_seq))
    }

    /// 推送远端游标。**不做读-比较-写**：服务端 `update_sync_cursor` 已单调合并
    /// （merge_cursor_monotonic + read/message/sync_at 取 max，有测试守护）——
    /// 客户端预读 GetSyncCursor 每次推进多一个 RPC 且缓存 miss 时触发服务端全量 bootstrap。
    async fn update_remote_cursor_seq(&self, conversation_id: &str, last_seq: u64) -> Result<()> {
        let local_read_seq = self
            .stores
            .conversations
            .get(conversation_id)
            .await
            .ok()
            .flatten()
            .and_then(|conversation| ReadPosition::from_conversation(&conversation).ack_read_seq())
            .unwrap_or(0);
        self.push_remote_cursor(conversation_id, last_seq, local_read_seq)
            .await
    }

    async fn push_remote_cursor(
        &self,
        conversation_id: &str,
        last_seq: u64,
        local_read_seq: u64,
    ) -> Result<()> {
        let resp = self
            .sync_request_use_case
            .request_update_cursor(UpdateSyncCursorSync {
                cursor: Some(MultiDeviceCursor {
                    device_id: self.sync_request_use_case.device_id().to_string(),
                    conversation_id: conversation_id.to_string(),
                    last_conversation_seq: last_seq,
                    last_sync_at: now_millis() as i64,
                    last_read_seq: local_read_seq,
                    last_message_seq: 0,
                }),
            })
            .await?;
        let Some(SyncResPayload::UpdateSyncCursor(res)) = resp.payload else {
            return Ok(());
        };
        let _ = res.cursor;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        sender: Arc<PacketSender>,
        stores: StoreProvider,
        bus: EventBus,
        event_deduper: EventDeduper,
        notification_pipeline: NotificationInboundPipeline,
        device_id: String,
        metrics: MetricsRecorder,
    ) -> Self {
        let sync_apply_use_case = SyncApplyUseCase::new(
            &crate::runtime::executor::PlatformClock,
            crate::infrastructure::protocol::send_ack::synthetic_ack_from_incoming,
            stores.store_ports(),
            bus.clone(),
            event_deduper,
            notification_pipeline,
        );
        let sync_request_use_case = SyncRequestUseCase::new(sender.clone(), device_id);
        Self {
            sender,
            stores,
            bus,
            sync_state: Mutex::new(SyncState::Idle),
            active_user_id: AsyncMutex::new(String::new()),
            sync_apply_use_case,
            sync_request_use_case,
            remote_cursor_flush: Arc::new(RemoteCursorFlushState::default()),
            remote_cursor_worker: OnceLock::new(),
            self_weak: OnceLock::new(),
            cold_bundle_continuation_in_flight: std::sync::atomic::AtomicBool::new(false),
            metrics,
        }
    }

    pub fn set_reliable_queue(&self, reliable_queue: Option<Arc<dyn ReliableSendQueuePort>>) {
        self.sync_apply_use_case.set_reliable_queue(reliable_queue);
    }

    async fn current_user_id(&self) -> String {
        self.active_user_id.lock().await.clone()
    }

    async fn save_cursor_with_remote(
        &self,
        user_id: &str,
        conversation_id: &str,
        last_seq: u64,
        proven_absent_seqs: &[u64],
    ) -> Result<()> {
        self.sync_apply_use_case
            .save_cursor_with_remote(
                user_id,
                conversation_id,
                last_seq,
                proven_absent_seqs,
                |_, conversation_id, last_seq| async move {
                    self.queue_remote_cursor(&conversation_id, last_seq).await
                },
            )
            .await
    }

    /// 远端游标推送入队（合并同会话取 max）。worker 已装载 → 去抖批量推；
    /// 未装载（测试 harness/裸构造）→ 内联推送，语义等价。
    async fn queue_remote_cursor(&self, conversation_id: &str, last_seq: u64) -> Result<()> {
        if self.remote_cursor_worker.get().is_none() {
            return self
                .update_remote_cursor_seq(conversation_id, last_seq)
                .await;
        }
        {
            let mut pending = self.remote_cursor_flush.pending.lock().await;
            let entry = pending.entry(conversation_id.to_string()).or_insert(0);
            *entry = (*entry).max(last_seq);
        }
        self.remote_cursor_flush.notify.notify_one();
        Ok(())
    }

    /// 水位/快照建立型游标保存（不做连续性钳制，见 `save_watermark_with_remote`）+ 远端合并推送。
    async fn save_watermark_cursor(
        &self,
        user_id: &str,
        cursor_key: &str,
        last_seq: u64,
    ) -> Result<()> {
        self.sync_apply_use_case
            .save_watermark_with_remote(user_id, cursor_key, last_seq, |_, key, seq| async move {
                self.queue_remote_cursor(&key, seq).await
            })
            .await
    }

    /// 关键事件检查点保存：无远端推送（检查点仅本设备语义），失败仅告警（幂等，下轮重查自愈）。
    async fn save_critical_checkpoint(&self, user_id: &str, cursor_key: &str, seq: u64) {
        if let Err(error) = self
            .sync_apply_use_case
            .save_watermark_with_remote(user_id, cursor_key, seq, |_, _, _| async { Ok(()) })
            .await
        {
            tracing::warn!(
                cursor_key = %cursor_key,
                seq,
                error = %error,
                "关键事件检查点保存失败，下轮重查（幂等）"
            );
        }
    }

    /// 启动远端游标冲刷 worker（builder 在 Arc 化后调用一次，幂等）。
    /// worker 持 Weak：adapter 释放 → worker 退出；推送失败仅 debug（advisory，下轮同步重推）。
    pub(crate) fn start_remote_cursor_flush_worker(self: &Arc<Self>) {
        let _ = self.self_weak.set(Arc::downgrade(self));
        if self.remote_cursor_worker.set(()).is_err() {
            return;
        }
        const FLUSH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(200);
        let weak = Arc::downgrade(self);
        let state = self.remote_cursor_flush.clone();
        crate::runtime::executor::spawn_background(async move {
            loop {
                state.notify.notified().await;
                crate::runtime::executor::delay(FLUSH_DEBOUNCE).await;
                let batch: Vec<(String, u64)> = {
                    let mut pending = state.pending.lock().await;
                    pending.drain().collect()
                };
                if batch.is_empty() {
                    continue;
                }
                let Some(adapter) = weak.upgrade() else {
                    break;
                };
                // read_seq 批量预取（冷启后批次可达 N，逐条点查在 IndexedDB 上放大）。
                let ids: Vec<String> = batch.iter().map(|(cid, _)| cid.clone()).collect();
                let read_seqs: HashMap<String, u64> = adapter
                    .stores
                    .conversations
                    .get_many(&ids)
                    .await
                    .map(|conversations| {
                        conversations
                            .into_iter()
                            .filter_map(|conversation| {
                                ReadPosition::from_conversation(&conversation)
                                    .ack_read_seq()
                                    .map(|seq| (conversation.conversation_id, seq))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for (conversation_id, last_seq) in batch {
                    let read_seq = read_seqs.get(&conversation_id).copied().unwrap_or(0);
                    if let Err(error) = adapter
                        .push_remote_cursor(&conversation_id, last_seq, read_seq)
                        .await
                    {
                        tracing::debug!(
                            conversation_id = %conversation_id,
                            last_seq,
                            error = %error,
                            "远端游标推送失败（advisory，下轮同步重推）"
                        );
                    }
                }
                drop(adapter);
            }
        });
    }

    /// I2 gap-too-large 快照切换：一次 `SyncSnapshotSync` 拉该会话最新页 + 权威已读/未读，
    /// 落库成功后把游标直接置到快照水位（守 I1：先数据后游标）；更旧历史留给按需 backfill。
    /// 返回切换后的游标水位（0 表示服务端未返回该会话行，游标不动）。
    async fn resync_conversation_from_snapshot(&self, conversation_id: &str) -> Result<u64> {
        let user_id = self.current_user_id().await;
        let res = self
            .sync_request_use_case
            .request_sync_snapshot(flare_proto::common::SyncSnapshotSync {
                conversation_ids: vec![conversation_id.to_string()],
                messages_per_conversation: DEFAULT_SYNC_LIMIT,
                include_deleted: false,
                include_conversations: false,
                snapshot_cursor: String::new(),
                newest_first: false,
                conversation_page_limit: 1,
            })
            .await?;
        let mut cutover_seq = 0u64;
        for row in res.conversations {
            if row.conversation_id != conversation_id {
                continue;
            }
            let last_seq = self
                .sync_apply_use_case
                .apply_snapshot_row(&user_id, SnapshotRow::from(row))
                .await?;
            if last_seq > 0 && !user_id.is_empty() {
                self.establish_snapshot_cursors(&user_id, conversation_id, last_seq)
                    .await?;
            }
            cutover_seq = last_seq;
        }
        tracing::info!(
            conversation_id = %conversation_id,
            cutover_seq,
            "gap-too-large 快照切换完成，游标已置服务端水位"
        );
        Ok(cutover_seq)
    }

    /// 快照建立型双位点：消息游标（无钳制水位）+ 关键事件位点一并置到快照水位。
    /// 快照行是服务端「当前态物化」（撤回/编辑/反应已反映在行内），≤last_seq 的事件
    /// 要么已体现在返回消息、要么指向不在本地的历史；不建立关键位点则冷启后首轮
    /// critical 扫描会对全部会话各发一个 QueryEvents（N 个空响应 RPC）。
    async fn establish_snapshot_cursors(
        &self,
        user_id: &str,
        conversation_id: &str,
        last_seq: u64,
    ) -> Result<()> {
        self.save_watermark_cursor(user_id, conversation_id, last_seq)
            .await?;
        self.save_critical_checkpoint(
            user_id,
            &critical_event_cursor_key(conversation_id),
            last_seq,
        )
        .await;
        Ok(())
    }

    fn transition_sync(&self, run: &SyncRunContext, event: SyncTransition) {
        let mut guard = match self.sync_state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!("sync state lock poisoned, recovering poisoned state");
                poisoned.into_inner()
            }
        };
        if let Ok(next) = SyncFsm::transition(*guard, &event) {
            *guard = next;
            drop(guard);
            self.bus.publish(SdkEvent::Sync(SyncNotify::StateChanged {
                run: run.clone(),
                state: next,
            }));
        } else {
            tracing::debug!("sync transition ignored: invalid state transition");
        }
    }

    /// 已读上报（ack.proto Ack.payload.read = ReadAck）。
    pub async fn send_read_ack(&self, conversation_id: &str, read_seq: u64) -> Result<()> {
        self.send_read_ack_impl(conversation_id, read_seq).await
    }

    /// 已读位点批量上报（登录前强推与后台 read_states 任务共用；**恒 delta**，I4）：
    /// 只上报"本地已读位点 > 上次已上报位点"的会话，O(会话数)→O(前进数)。
    /// 普通位点按已发送水位去重。显式离线已读一直重发，直到权威读位确认。
    pub async fn push_local_read_states(
        &self,
        conversations: &[crate::domain::Conversation],
    ) -> Result<usize> {
        // 一次批量读全部已上报位点（逐会话 get_raw 在重连/热启是 N 次点查）。
        // 批量失败 → 空表 → 全部视为前进（保守重推，不欠推）。
        let ack_keys: Vec<String> = conversations
            .iter()
            .map(|conversation| Self::read_ack_cursor_key(&conversation.conversation_id))
            .collect();
        let acked = self
            .stores
            .cursors
            .get_raws(&ack_keys)
            .await
            .unwrap_or_default();

        let mut ack_count = 0usize;
        let mut skipped = 0usize;
        for (conversation, ack_key) in conversations.iter().zip(&ack_keys) {
            let pending = crate::domain::pending_read_seq(conversation);
            let Some(read_seq) =
                pending.or_else(|| ReadPosition::from_conversation(conversation).ack_read_seq())
            else {
                continue;
            };
            let advanced = acked
                .get(ack_key)
                .and_then(|raw| raw.parse::<u64>().ok())
                .map(|last| read_seq > last)
                // 未知/解析失败视为前进 → 上报（保守）。
                .unwrap_or(true);
            if pending.is_none() && !advanced {
                skipped = skipped.saturating_add(1);
                continue;
            }
            self.send_read_ack_impl(&conversation.conversation_id, read_seq)
                .await?;
            self.remember_read_ack(&conversation.conversation_id, read_seq)
                .await;
            ack_count = ack_count.saturating_add(1);
        }
        if ack_count > 0 || skipped > 0 {
            tracing::debug!(ack_count, skipped, "pushed local read states to server");
        }
        Ok(ack_count)
    }

    fn read_ack_cursor_key(conversation_id: &str) -> String {
        format!("read_ack:{conversation_id}")
    }

    async fn remember_read_ack(&self, conversation_id: &str, read_seq: u64) {
        let key = Self::read_ack_cursor_key(conversation_id);
        if let Err(error) = self
            .stores
            .cursors
            .save_raw(&key, &read_seq.to_string())
            .await
        {
            tracing::warn!(conversation_id, error = %error, "记录已读上报位点失败，下次将重复上报");
        }
    }

    /// 冷启动/重连拉摘要前，先把本地**前进过的**已读位点推给服务端（delta），
    /// 使 participants 表读位与客户端一致、摘要 `last_read_seq` 不依赖反推。
    /// 冷启本地为空=天然 no-op；重连未前进=零 ack（I4 重连轻量化）。
    async fn push_local_read_states_before_summary_sync(&self) -> Result<usize> {
        let list = self.stores.conversations.list().await?;
        self.push_local_read_states(&list).await
    }

    async fn send_read_ack_impl(&self, conversation_id: &str, read_seq: u64) -> Result<()> {
        let ack = build_read_ack(
            self.sync_request_use_case.device_id(),
            conversation_id,
            read_seq,
        );
        self.sender.send_ack(&ack).await
    }

    /// 显式建群：把整张成员表一次性交服务端建群（之后消息不再携带成员表）。返回服务端是否建群成功；
    /// 失败（返回 false 或网络错误）时调用方回退到"首条消息携带成员表"的兜底建群。
    pub async fn ensure_conversation(
        &self,
        conversation_id: &str,
        conversation_type: i32,
        business_type: &str,
        channel_id: &str,
        member_ids: Vec<String>,
    ) -> Result<bool> {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversation_id is required",
            ));
        }
        let resp = self
            .sync_request_use_case
            .request_ensure_conversation(EnsureConversationSync {
                conversation_id: conversation_id.to_string(),
                conversation_type,
                business_type: business_type.to_string(),
                channel_id: channel_id.to_string(),
                member_ids,
            })
            .await?;
        match resp.payload {
            Some(SyncResPayload::EnsureConversation(res)) => Ok(res.ok),
            _ => Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "unexpected ensure conversation sync response",
            )),
        }
    }

    /// 上行同步当前用户的会话偏好（置顶/免打扰/归档/草稿/大群全部消息通知）。
    pub async fn push_conversation_user_settings(
        &self,
        conversation_id: &str,
        base_settings_version: u64,
        patch: ConversationUserSettingsPatch,
    ) -> Result<()> {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversation_id is required",
            ));
        }
        let resp = self
            .sync_request_use_case
            .request_conversation_user_settings(ConversationUserSettingsSync {
                conversation_id: conversation_id.to_string(),
                is_pinned: patch.is_pinned,
                is_muted: patch.is_muted,
                is_archived: patch.is_archived,
                draft: patch.draft,
                base_settings_version,
                clear_history_through_seq: patch.clear_history_through_seq,
                notify_all: patch.notify_all,
            })
            .await?;
        let Some(SyncResPayload::ConversationUserSettings(res)) = resp.payload else {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "unexpected conversation user settings sync response",
            ));
        };
        let Some(settings) = res.settings else {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "conversation user settings sync response missing settings",
            ));
        };
        if patch.clear_history_through_seq.is_some()
            && settings.history_cleared_through_seq.is_none()
        {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "server did not confirm the conversation history cutoff",
            ));
        }
        if let Some(mut conversation) = self.stores.conversations.get(conversation_id).await? {
            if let Some(cutoff) = settings.history_cleared_through_seq {
                let confirmed_floor =
                    crate::domain::local_cleared_through_seq(&conversation.ext).max(cutoff);
                crate::domain::set_local_cleared_through_seq(
                    &mut conversation.ext,
                    confirmed_floor,
                );
                conversation.visible_after_seq =
                    conversation.visible_after_seq.max(confirmed_floor);
                if cutoff > 0 && conversation.max_seq <= cutoff {
                    conversation.last_message_id = None;
                    conversation.last_sender_id = None;
                    conversation.last_message_at = None;
                    conversation.last_message_preview = None;
                    conversation.last_message = None;
                    conversation.unread_count = 0;
                }
                conversation.last_read_seq = conversation.last_read_seq.max(cutoff);
            }
            conversation.is_pinned = settings.is_pinned;
            conversation.is_muted = settings.is_muted;
            conversation.is_mention_only = Some(settings.is_mention_only);
            conversation.is_archived = settings.is_archived;
            conversation.draft = non_empty(&settings.draft);
            set_notify_all(&mut conversation, settings.notify_all);
            apply_remote_settings_version(&mut conversation, settings.settings_version);
            self.stores
                .conversations
                .save_batch(&[conversation])
                .await?;
        }
        Ok(())
    }

    pub async fn push_conversation_user_settings_from_local(
        &self,
        conversation_id: &str,
        base_settings_version: u64,
        conversation: &crate::domain::Conversation,
    ) -> Result<()> {
        self.push_conversation_user_settings(
            conversation_id,
            base_settings_version,
            ConversationUserSettingsPatch {
                is_pinned: Some(conversation.is_pinned),
                is_muted: Some(conversation.is_muted),
                is_archived: Some(conversation.is_archived),
                draft: conversation.draft.clone(),
                notify_all: crate::domain::conversation::model::user_settings::notify_all_in(
                    &conversation.ext,
                ),
                ..Default::default()
            },
        )
        .await
    }

    /// 将 SyncRes.payload.single_conversation 转为事件列表并落库、发布、更新游标
    async fn apply_sync_res_single(
        &self,
        run: &SyncRunContext,
        conversation_id: &str,
        resp: &SyncRes,
        requested_after_seq: u64,
        requested_cursor: &str,
    ) -> Result<(u64, bool, String)> {
        let sc = match &resp.payload {
            Some(SyncResPayload::SingleConversation(s)) => s,
            _ => {
                tracing::warn!(conversation_id = %conversation_id, "同步响应payload为空或类型不匹配");
                self.transition_sync(run, SyncTransition::SyncDone);
                return Ok((0, false, String::new()));
            }
        };

        tracing::debug!(
            conversation_id = %conversation_id,
            items_count = sc.items.len(),
            max_seq = sc.max_conversation_seq,
            has_more = sc.has_more,
            "收到消息同步响应"
        );

        // I2：服务端明示增量窗口已失效 → 放弃本页增量回放，切快照重建（游标置服务端水位）。
        // 不推进游标的页不做重建：重建会把游标挪到服务端水位。
        if run.advances_cursor && snapshot_cutover_required(sc.stale.as_ref(), sc.hints.as_ref()) {
            tracing::warn!(
                conversation_id = %conversation_id,
                stale = ?sc.stale,
                "服务端建议快照重建，切换 gap-too-large 快照路径"
            );
            let cutover_seq = self
                .resync_conversation_from_snapshot(conversation_id)
                .await?;
            self.transition_sync(run, SyncTransition::SyncDone);
            return Ok((cutover_seq, false, String::new()));
        }

        let user_id = self.current_user_id().await;
        let cursor_seq = if user_id.is_empty() {
            0
        } else {
            self.stores
                .cursors
                .get_conversation_cursor(&user_id, conversation_id)
                .await?
                .map(|c| c.last_seq)
                .unwrap_or(0)
        };
        let cleared_floor = self
            .stores
            .conversations
            .get(conversation_id)
            .await?
            .map(|c| crate::domain::sync_visibility_floor(&c))
            .unwrap_or(0);
        // 不推进游标的页从请求位点起算：它可能在游标之上，也可能远在游标之下。
        let decode_after_seq = if run.advances_cursor {
            cursor_seq.min(requested_after_seq)
        } else {
            requested_after_seq
        }
        .max(cleared_floor);

        tracing::debug!(
            conversation_id = %conversation_id,
            cursor_seq = cursor_seq,
            requested_after_seq = requested_after_seq,
            cleared_floor = cleared_floor,
            decode_after_seq = decode_after_seq,
            "本地已知消息seq"
        );

        let applied = self
            .sync_apply_use_case
            .apply_single_conversation_page(
                conversation_id,
                &user_id,
                decode_after_seq,
                &SyncPage::from(sc),
                if run.reason == crate::domain::sync::model::SyncReason::Startup {
                    InboundDelivery::HistoryReplay
                } else {
                    InboundDelivery::CatchUp
                },
            )
            .await?;
        if applied.has_decoded_items {
            self.transition_sync(run, SyncTransition::DataReceived);
        }
        // 冷启 tail 页是快照语义（最新一段 + 服务端水位，旧史按需回溯）：
        // 按增量页要求「从 0 连续」永远不成立，游标会卡死在 0，实时消息也进不了时间线。
        if is_cold_start_tail_snapshot(
            requested_after_seq,
            requested_cursor,
            applied.has_decoded_items,
            applied.max_seq,
            applied.remote_max_seq,
        ) {
            tracing::info!(
                conversation_id = %conversation_id,
                remote_max_seq = applied.remote_max_seq,
                item_count = sc.items.len(),
                "冷启 tail 页按快照采信：游标推到服务端水位，旧史留给按需回溯"
            );
            // 尾页证明从页内最小 seq 到水位，不从 1 起：更旧的历史留给往旧翻页时回填。
            self.sync_apply_use_case
                .record_coverage(
                    conversation_id,
                    crate::domain::timeline::tail_page_range(
                        applied.min_item_seq,
                        applied.remote_max_seq.max(applied.max_item_seq),
                    ),
                )
                .await;
            if !user_id.is_empty() && run.advances_cursor {
                self.save_watermark_cursor(&user_id, conversation_id, applied.remote_max_seq)
                    .await?;
            }
            self.transition_sync(run, SyncTransition::SyncDone);
            return Ok((applied.remote_max_seq, false, String::new()));
        }

        if applied.has_seq_gap {
            tracing::warn!(
                conversation_id = %conversation_id,
                cursor_seq,
                requested_after_seq,
                decode_after_seq,
                safe_max_seq = applied.max_seq,
                remote_max_seq = applied.remote_max_seq,
                "消息同步未到达远端水位，保留 cursor 在连续位点并等待后续补偿"
            );
        }
        if applied.max_seq > cursor_seq && !user_id.is_empty() && run.advances_cursor {
            self.save_cursor_with_remote(
                &user_id,
                conversation_id,
                applied.max_seq,
                &applied.absent_seqs,
            )
            .await?;
        }
        if applied.has_more {
            self.transition_sync(run, SyncTransition::BatchDone);
        } else {
            self.transition_sync(run, SyncTransition::SyncDone);
        }
        Ok((applied.max_seq, applied.has_more, applied.next_cursor))
    }

    async fn request_single_page(
        &self,
        run: &SyncRunContext,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
        cursor: String,
    ) -> Result<(u64, bool, String)> {
        tracing::debug!(
            conversation_id = %conversation_id,
            last_seq = last_seq,
            limit = limit,
            cursor = %cursor,
            "请求消息同步页面"
        );
        let response = request_sync_page_with_retry(conversation_id, || {
            self.sync_request_use_case.request_single_page(
                conversation_id,
                last_seq,
                limit,
                cursor.clone(),
            )
        })
        .await;
        match response {
            Ok(response) => {
                self.apply_sync_res_single(run, conversation_id, &response, last_seq, &cursor)
                    .await
            }
            Err(error) => {
                self.transition_sync(run, SyncTransition::SyncFailed);
                Err(error)
            }
        }
    }

    async fn request_query_events(&self, req: QueryEventsSync) -> Result<SyncRes> {
        self.sync_request_use_case.request_query_events(req).await
    }

    /// 关键事件回放补偿。`conversations` 由调用方提供（sync phase 内传共享快照，×N list 查询→×1）。
    pub async fn sync_critical_events(
        &self,
        conversations: &[crate::domain::Conversation],
    ) -> Result<()> {
        let user_id = self.current_user_id().await;
        if user_id.is_empty() || conversations.is_empty() {
            return Ok(());
        }

        let total = conversations.len();
        let mut skipped = 0usize;
        for conversation in conversations {
            let summary_max_seq = conversation.max_seq;
            let conversation_id = conversation.conversation_id.clone();
            if conversation_id.trim().is_empty() {
                continue;
            }
            let cursor_key = critical_event_cursor_key(&conversation_id);
            let mut after_seq = self
                .stores
                .cursors
                .get_conversation_cursor(&user_id, &cursor_key)
                .await?
                .map(|c| c.last_seq as i64)
                .unwrap_or(0);

            if watermark_provably_clean(summary_max_seq, after_seq.max(0) as u64) {
                skipped = skipped.saturating_add(1);
                continue;
            }
            let mut fully_caught_up = false;

            loop {
                let req = QueryEventsReqV1 {
                    conversation_id: conversation_id.clone(),
                    after_seq: after_seq.max(0) as u64,
                    before_seq: 0,
                    limit: 200,
                    event_types: SyncPolicy::critical_event_query_plan().event_types,
                    include_deleted: true,
                };
                let resp = match self
                    .request_query_events(QueryEventsSync {
                        conversation_id: req.conversation_id,
                        after_conversation_seq: req.after_seq,
                        before_conversation_seq: req.before_seq,
                        limit: req.limit,
                        event_types: req.event_types,
                        include_deleted: req.include_deleted,
                        replay_preset: 0,
                        client_last_applied_conversation_seq: after_seq.max(0) as u64,
                    })
                    .await
                {
                    Ok(resp) => resp,
                    Err(e) => {
                        tracing::warn!(
                            conversation_id = %conversation_id,
                            error = %e,
                            after_seq,
                            "关键事件回放请求失败，跳过该会话本轮后台补偿"
                        );
                        break;
                    }
                };
                let Some(SyncResPayload::QueryEvents(query_res)) = resp.payload else {
                    break;
                };
                // I2：事件流缺口不可回放（服务端返回 stale/resync 建议）→ 快照重建该会话，
                // 事件游标跳到快照水位（快照已物化事件最终态，≤水位的事件被快照覆盖）。
                if snapshot_cutover_required(query_res.stale.as_ref(), query_res.hints.as_ref()) {
                    // 快照切换在 resync 内一并建立消息游标 + 关键事件位点（双位点同源）。
                    if let Err(e) = self
                        .resync_conversation_from_snapshot(&conversation_id)
                        .await
                    {
                        tracing::warn!(
                            conversation_id = %conversation_id,
                            error = %e,
                            "关键事件缺口快照切换失败，保留游标下轮重试"
                        );
                    }
                    break;
                }
                let envelope = query_res.envelope.unwrap_or_default();
                let applied_event_seqs = self
                    .sync_apply_use_case
                    .apply_critical_events(&user_id, &envelope.events)
                    .await;
                let safe_event_seq = max_applied_event_prefix_seq(
                    after_seq.max(0) as u64,
                    &envelope.events,
                    &applied_event_seqs,
                );
                if safe_event_seq > after_seq.max(0) as u64 {
                    after_seq = safe_event_seq as i64;
                    self.save_critical_checkpoint(&user_id, &cursor_key, safe_event_seq)
                        .await;
                }
                if envelope.max_conversation_seq > safe_event_seq {
                    tracing::warn!(
                        conversation_id = %conversation_id,
                        after_seq,
                        safe_event_seq,
                        remote_max_seq = envelope.max_conversation_seq,
                        "关键事件回放未连续完成，保留 cursor 等待后续重放"
                    );
                    break;
                }
                if !envelope.has_more || envelope.max_conversation_seq == 0 {
                    fully_caught_up = true;
                    break;
                }
            }

            // I4：本会话事件已拉到服务端水位 → 把检查位点抬到摘要水位，
            // 使下一轮（重连/前台高频触发）可证明跳过，QueryEvents 从 O(会话数) 降为 O(变化)。
            if fully_caught_up && summary_max_seq > after_seq.max(0) as u64 {
                self.save_critical_checkpoint(&user_id, &cursor_key, summary_max_seq)
                    .await;
            }
        }
        tracing::debug!(total, skipped, "critical events sweep done (changed-only)");
        Ok(())
    }
}

impl SessionSyncRunner for SyncProtocolAdapter {
    fn request_history_visibility_sync(
        &self,
        user_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let user_id = user_id.to_owned();
        Box::pin(async move {
            self.sync_conversation_summaries(
                &user_id,
                SyncRunContext::silent_multidevice_private_data(),
            )
            .await
        })
    }

    fn request_message_sync(
        &self,
        conversation_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let id = conversation_id.to_string();
        Box::pin(async move { self.sync_conversation(&id).await })
    }

    fn request_message_sync_from_seq(
        &self,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let id = conversation_id.to_string();
        Box::pin(async move { self.sync_conversation_from_seq(&id, last_seq, limit).await })
    }

    fn request_message_backfill_before_seq(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: i32,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + '_>> {
        let id = conversation_id.to_string();
        Box::pin(async move {
            self.sync_conversation_backfill_before_seq(&id, before_seq, limit)
                .await
        })
    }

    fn request_message_page_after_seq_detached(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: i32,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + '_>> {
        let id = conversation_id.to_string();
        Box::pin(async move {
            self.sync_conversation_page_after_seq_detached(&id, after_seq, limit)
                .await
                .map(|(_, has_more)| has_more)
        })
    }

    fn send_read_ack(
        &self,
        conversation_id: &str,
        read_seq: u64,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let id = conversation_id.to_string();
        Box::pin(async move { self.send_read_ack_impl(&id, read_seq).await })
    }

    fn request_participants_sync(
        &self,
        conversation_id: &str,
        limit: i32,
    ) -> Pin<
        Box<
            dyn std::future::Future<Output = Result<Vec<crate::domain::ConversationParticipant>>>
                + Send
                + '_,
        >,
    > {
        let id = conversation_id.to_string();
        Box::pin(async move { self.sync_conversation_participants(&id, limit).await })
    }
}

impl ConversationSettingsSync for SyncProtocolAdapter {
    fn push_conversation_user_settings<'a>(
        &'a self,
        conversation_id: &'a str,
        base_settings_version: u64,
        patch: ConversationUserSettingsPatch,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(SyncProtocolAdapter::push_conversation_user_settings(
            self,
            conversation_id,
            base_settings_version,
            patch,
        ))
    }

    fn ensure_conversation<'a>(
        &'a self,
        conversation_id: &'a str,
        conversation_type: i32,
        business_type: &'a str,
        channel_id: &'a str,
        member_ids: Vec<String>,
    ) -> Pin<Box<dyn Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(SyncProtocolAdapter::ensure_conversation(
            self,
            conversation_id,
            conversation_type,
            business_type,
            channel_id,
            member_ids,
        ))
    }
}

impl ConversationSummarySync for SyncProtocolAdapter {
    fn sync_conversation_summaries(
        &self,
        user_id: &str,
        run: SyncRunContext,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let user_id = user_id.to_string();
        Box::pin(async move { self.sync_conversations_with_context(&user_id, run).await })
    }

    fn sync_foreground_convergence(
        &self,
        user_id: &str,
        run: SyncRunContext,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let user_id = user_id.to_string();
        Box::pin(async move {
            self.sync_conversations_with_context(&user_id, run).await?;
            let conversations = self.stores.conversations.list().await?;
            self.sync_critical_events(&conversations).await
        })
    }
}

impl SyncResponseHandler for SyncProtocolAdapter {
    fn handle_sync_response(
        &self,
        resp: SyncRes,
    ) -> Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self
                .sync_request_use_case
                .handle_response(resp.clone())
                .await
            {
                return;
            }
            if resp.payload.is_none() {
                tracing::warn!("sync response has no payload, ignored");
            }
        })
    }
}

fn critical_event_cursor_key(conversation_id: &str) -> String {
    format!("{CRITICAL_EVENT_CURSOR_KEY}:{conversation_id}")
}

fn max_applied_event_prefix_seq(
    known_seq: u64,
    events: &[flare_proto::common::Event],
    applied_seqs: &[u64],
) -> u64 {
    if events.is_empty() {
        return known_seq;
    }

    let applied = applied_seqs
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let mut cursor = known_seq;
    for event in events {
        let seq = event.conversation_seq;
        if seq <= cursor {
            continue;
        }
        if applied.contains(&seq) {
            cursor = seq;
            continue;
        }
        break;
    }
    cursor
}

#[path = "adapter_runs.rs"]
mod runs;
use runs::is_cold_start_tail_snapshot;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/sync/adapter_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/sync/adapter_coverage_tests.rs"]
mod coverage_tests;
