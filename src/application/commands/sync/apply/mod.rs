pub(crate) mod coverage;
pub(crate) mod decoding;
pub(crate) mod display;
pub(crate) mod event_applier;
pub(crate) mod event_deduper;
pub(crate) mod models;

use crate::application::{ConversationLocalLifecycle, InboundSource};

use crate::application::commands::message::inbound::ApplyInbound;
use crate::application::commands::sync::apply::decoding::decode_single_conversation_items;
use crate::application::commands::sync::apply::event_applier::SyncEventApplier;
use crate::application::commands::sync::apply::models::{
    AppliedConversationIncremental, AppliedSingleConversationPage, ReplayMode,
};
use crate::application::commands::{ConversationCommandUseCase, EventDeduper};

use crate::application::commands::notification::NotificationInboundPipeline;
use crate::domain::IMMessage;
use crate::domain::ReliableSendQueuePort;
use crate::domain::notification::port::InboundDelivery;
use crate::domain::sync::{ConversationsPage, SnapshotRow, SyncPage};
use crate::domain::timeline::{
    contiguous_message_seq, contiguous_page_range, cursor_advance_range, snapshot_rows_range,
};
use crate::domain::transaction::StorePorts;
use crate::domain::{
    ConversationIdRewrite, ConversationIdentityService, SeqRange, SyncCursorVo,
    local_cleared_through_seq, stamp_tombstone_floor, tombstone_blocks_summary,
};
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{ConversationEvent, EventBus, SdkEvent};

pub struct SyncApplyUseCase {
    clock: &'static dyn crate::domain::link::port::Clock,
    stores: StorePorts,
    bus: EventBus,
    event_applier: SyncEventApplier,
    notification_pipeline: NotificationInboundPipeline,
    inbound: ApplyInbound,
}

impl SyncApplyUseCase {
    pub(crate) fn new(
        clock: &'static dyn crate::domain::link::port::Clock,
        codec: crate::domain::sync::port::SyncRecordCodec,
        stores: StorePorts,
        bus: EventBus,
        event_deduper: EventDeduper,
        notification_pipeline: NotificationInboundPipeline,
    ) -> Self {
        let event_applier =
            SyncEventApplier::new(codec, stores.clone(), bus.clone(), event_deduper);
        let inbound = ApplyInbound::new(codec.incoming_ack, &stores, &bus, None);
        Self {
            clock,
            stores,
            bus,
            event_applier,
            notification_pipeline,
            inbound,
        }
    }

    pub fn set_reliable_queue(
        &self,
        reliable_queue: Option<std::sync::Arc<dyn ReliableSendQueuePort>>,
    ) {
        self.inbound.set_reliable_queue(reliable_queue);
    }

    async fn local_message_sync_start_seq(
        &self,
        user_id: &str,
        conversation_id: &str,
    ) -> Result<u64> {
        let cursor_seq = self
            .stores
            .cursors
            .get_conversation_cursor(user_id, conversation_id)
            .await?
            .map(|cursor| cursor.last_seq)
            .unwrap_or_default();
        let local_max_seq = self
            .stores
            .conversations
            .get_local_max_seq(conversation_id)
            .await?;
        let tombstone_floor = ConversationLocalLifecycle::read_tombstone(
            self.stores.cursors.as_ref(),
            conversation_id,
        )
        .await?
        .map_or(0, |tombstone| tombstone.deleted_through_seq);
        let cleared_floor = self
            .stores
            .conversations
            .get(conversation_id)
            .await?
            .map(|conversation| crate::domain::sync_visibility_floor(&conversation))
            .unwrap_or_default()
            .max(tombstone_floor);
        Ok(local_message_sync_start_seq(
            cursor_seq,
            local_max_seq,
            cleared_floor,
        ))
    }

    pub async fn apply_single_conversation_page(
        &self,
        conversation_id: &str,
        user_id: &str,
        known_seq: u64,
        response: &SyncPage,
        delivery: InboundDelivery,
    ) -> Result<AppliedSingleConversationPage> {
        let decoded = decode_single_conversation_items(response, known_seq);
        // seq 不超过游标的是历史：冷启尾页或快照已把游标推过它们。现读游标，因为页可能在游标
        // 推进之前请求、之后才到；跨游标的页只把游标之上的部分按原投递方式处理。
        let replayed_through_seq = self
            .stores
            .cursors
            .get_conversation_cursor(user_id, conversation_id)
            .await?
            .map(|cursor| cursor.last_seq)
            .unwrap_or_default();

        // A later event can target a message delivered in this page. Materialize and
        // publish the message batch before applying its mutations.
        self.persist_converged_messages(user_id, decoded.messages, delivery, replayed_through_seq)
            .await?;

        // I1 顺序契约：游标只计入「落库有保证」的 seq——消息/skip/tombstone（save_batch 失败整页出错）
        // + 应用**成功**的事件。失败事件留在游标之外形成缺口，由既有 has_seq_gap 补拉重放；
        // 若在此处计入解码 seq，游标会越过失败事件造成永久丢失。
        let event_outcomes = self
            .event_applier
            .apply_events(user_id, &decoded.events, ReplayMode::SingleConversation)
            .await;
        let has_unapplied_entries =
            decoded.has_invalid_entries || event_outcomes.iter().any(|applied| !applied);
        let mut absent_seqs = decoded.absent_item_seqs;
        let mut applied_item_seqs = decoded.covered_item_seqs;
        for (seq, applied) in decoded.event_item_seqs.into_iter().zip(event_outcomes) {
            if seq > 0 && applied {
                absent_seqs.push(seq);
                applied_item_seqs.push(seq);
            }
        }

        applied_item_seqs.sort_unstable();
        let safe_max_seq = contiguous_message_seq(known_seq, &applied_item_seqs);
        // 连续同步页证明 (known_seq, safe_max_seq]：其中每个 seq 都已落库成消息、应用成事件，
        // 或由 skip/tombstone 证明没有消息。
        self.record_coverage(
            conversation_id,
            contiguous_page_range(known_seq, safe_max_seq),
        )
        .await;
        let min_item_seq = applied_item_seqs
            .iter()
            .copied()
            .find(|seq| *seq > 0)
            .unwrap_or(0);
        let max_item_seq = applied_item_seqs.last().copied().unwrap_or(0);
        let has_seq_gap = response.max_conversation_seq > safe_max_seq;
        let tail_proves_watermark = has_seq_gap
            && !has_unapplied_entries
            && known_seq == 0
            && min_item_seq > 0
            && contiguous_message_seq(min_item_seq - 1, &applied_item_seqs)
                >= response.max_conversation_seq;
        if has_seq_gap {
            tracing::warn!(
                conversation_id = %conversation_id,
                known_seq,
                safe_max_seq,
                remote_max_seq = response.max_conversation_seq,
                item_count = response.entries.len(),
                "消息同步响应存在非连续 seq，游标只推进到已落库连续位点"
            );
        }

        Ok(AppliedSingleConversationPage {
            has_decoded_items: decoded.has_decoded_items,
            max_seq: safe_max_seq,
            remote_max_seq: response.max_conversation_seq,
            has_more: response.has_more || has_seq_gap || has_unapplied_entries,
            next_cursor: response.next_cursor.clone(),
            has_seq_gap,
            absent_seqs,
            min_item_seq,
            max_item_seq,
            tail_proves_watermark,
            has_unapplied_entries,
        })
    }

    /// I2 gap-too-large 快照切换：应用一行会话快照（最新页消息 + 服务端权威已读/未读），
    /// 返回快照水位 `last_conversation_seq` 供调用方在**落库成功后**推进游标（守 I1 顺序契约）。
    /// 更旧历史不在此拉取——由既有 backfill 按需补。
    pub async fn apply_snapshot_row(&self, user_id: &str, row: SnapshotRow) -> Result<u64> {
        if let Some(tombstone) = ConversationLocalLifecycle::read_tombstone(
            self.stores.cursors.as_ref(),
            &row.conversation_id,
        )
        .await?
            && tombstone_blocks_summary(&tombstone, row.last_conversation_seq)
        {
            return Ok(row.last_conversation_seq.max(tombstone.deleted_through_seq));
        }
        // 快照行是会话最新的若干条消息，证明它们之间没有别的消息（不延到水位）。
        let proven =
            snapshot_rows_range(row.messages.iter().map(|message| message.conversation_seq));
        // 按值消费：快照行的消息 move 进收敛管线（冷启 bundle 每页 50×30 条，免整页深拷贝）。
        let messages = row
            .messages
            .into_iter()
            .map(IMMessage::try_from)
            .collect::<Result<Vec<_>>>()?;
        self.persist_converged_messages(user_id, messages, InboundDelivery::HistoryReplay, 0)
            .await?;
        Self::apply_remote_read(
            &self.stores,
            user_id,
            &row.conversation_id,
            row.last_read_seq,
            Some((row.last_conversation_seq, row.unread_count)),
        )
        .await?;
        self.record_coverage(&row.conversation_id, proven).await;
        Ok(row.last_conversation_seq)
    }

    pub(crate) async fn apply_remote_read(
        stores: &StorePorts,
        user_id: &str,
        id: &str,
        server_seq: u64,
        snapshot_unread: Option<(u64, u32)>,
    ) -> Result<()> {
        let store = &stores.conversations;
        while let Some(current) = store.get(id).await? {
            let mut next = current.clone();
            let confirmed = crate::domain::pending_read_seq(&current)
                .is_some_and(|desired| desired <= server_seq);
            if confirmed {
                crate::domain::set_read_intent(&mut next, None);
            }
            if let Some((snapshot_max, unread)) = snapshot_unread
                .filter(|(max, _)| *max >= current.max_seq && server_seq >= current.last_read_seq)
            {
                next.unread_count = unread;
                next.last_read_seq = server_seq;
                next.max_seq = snapshot_max.max(server_seq);
                if unread == 0 {
                    next.mention_count = 0;
                    next.mention_me = false;
                }
            } else if server_seq > current.last_read_seq {
                next.max_seq = current.max_seq.max(server_seq);
                next.unread_count = ConversationCommandUseCase::unread_after_read(
                    Some(stores.messages.as_ref()),
                    &current,
                    server_seq,
                    next.max_seq,
                    user_id,
                )
                .await?;
                next.last_read_seq = server_seq;
            } else if !confirmed {
                break;
            }
            if next.unread_count == 0 {
                next.mention_count = 0;
                next.mention_me = false;
            }
            crate::domain::reconcile_projection_receipt_for_read(&mut next)?;
            if crate::domain::message_projection_matches(&current, &next)
                || store.commit_message_projection(&current, &next).await?
            {
                break;
            }
        }
        Ok(())
    }

    /// 消息收敛落库管线（页应用/快照行应用共用）：身份规范化、pending 合并与可见性过滤 →
    /// durable 落库 + 会话投影 → 视图/通知投递。`save_batch` 失败向上传播（游标因此不动，守 I1）。
    async fn persist_converged_messages(
        &self,
        user_id: &str,
        messages: Vec<IMMessage>,
        delivery: InboundDelivery,
        replayed_through_seq: u64,
    ) -> Result<()> {
        let batch = self
            .inbound
            .prepare(user_id, messages, InboundSource::SyncReplay)
            .await?;
        self.inbound
            .persist(&batch.durable, user_id, InboundSource::SyncReplay)
            .await?;
        let (history, fresh): (Vec<_>, Vec<_>) = batch
            .into_notifications()
            .into_iter()
            .partition(|message| (1..=replayed_through_seq).contains(&message.conversation_seq));
        self.notification_pipeline
            .finish_batch_with_delivery(history, InboundDelivery::HistoryReplay, user_id)
            .await;
        self.notification_pipeline
            .finish_batch_with_delivery(fresh, delivery, user_id)
            .await;
        Ok(())
    }

    pub async fn apply_critical_events(
        &self,
        user_id: &str,
        events: &[flare_im_core_protocol::common::Event],
    ) -> Vec<u64> {
        let outcomes = self
            .event_applier
            .apply_events(user_id, events, ReplayMode::CriticalEvents)
            .await;
        events
            .iter()
            .zip(outcomes)
            .filter(|(_, applied)| *applied)
            .map(|(event, _)| event.conversation_seq)
            .collect()
    }

    pub async fn apply_conversations(
        &self,
        user_id: &str,
        response: &ConversationsPage,
    ) -> Result<AppliedConversationIncremental> {
        let mut conversation_ids = Vec::new();
        let mut message_sync_conversation_ids = Vec::new();
        let mut conversations = Vec::new();

        let mut candidate_ids = Vec::new();
        let mut candidates = Vec::new();
        for mut conversation in response
            .conversations
            .iter()
            .filter(|conversation| !is_hidden_internal_conversation(&conversation.conversation_id))
            .cloned()
        {
            if let Some(rewrite) =
                ConversationIdentityService::canonicalize_single_chat_conversation(
                    &mut conversation,
                    user_id,
                )
            {
                self.apply_conversation_identity_rewrite(&rewrite).await?;
            }
            if is_hidden_internal_conversation(&conversation.conversation_id) {
                tracing::warn!(
                    conversation_id = %conversation.conversation_id,
                    "drop invalid or hidden conversation summary before local save"
                );
                continue;
            }
            candidate_ids.push(conversation.conversation_id.clone());
            candidates.push(conversation);
        }
        let tombstones = ConversationLocalLifecycle::read_tombstones(
            self.stores.cursors.as_ref(),
            &candidate_ids,
        )
        .await?;
        let mut revived_tombstone_ids = Vec::new();
        for mut conversation in candidates {
            if let Some(tombstone) = tombstones.get(&conversation.conversation_id) {
                if tombstone_blocks_summary(tombstone, conversation.max_seq) {
                    continue;
                }
                stamp_tombstone_floor(&mut conversation, tombstone.deleted_through_seq);
                revived_tombstone_ids.push(conversation.conversation_id.clone());
            }
            conversation_ids.push(conversation.conversation_id.clone());
            conversations.push(conversation);
        }

        if conversations.is_empty() {
            tracing::debug!(
                has_more = response.has_more,
                server_cursor = %response.next_cursor,
                "会话增量同步无变更"
            );
        } else {
            self.merge_conversation_summaries(
                user_id,
                &mut conversations,
                &mut message_sync_conversation_ids,
            )
            .await?;
            for revived_id in revived_tombstone_ids {
                ConversationLocalLifecycle::clear_tombstone(
                    self.stores.cursors.as_ref(),
                    &revived_id,
                )
                .await?;
            }
        }

        self.bus
            .emit(SdkEvent::Conversation(ConversationEvent::Synced {
                conversation_ids: conversation_ids.clone(),
            }));

        Ok(AppliedConversationIncremental {
            has_more: response.has_more,
            message_sync_conversation_ids,
            synced_conversation_ids: conversation_ids,
        })
    }

    async fn merge_conversation_summaries(
        &self,
        user_id: &str,
        conversations: &mut [crate::domain::Conversation],
        message_sync_conversation_ids: &mut Vec<String>,
    ) -> Result<()> {
        for conversation in conversations.iter() {
            if conversation.conversation_id.trim().is_empty() {
                continue;
            }
            let remote_target_seq = remote_conversation_target_seq(conversation);
            if remote_target_seq == 0 {
                continue;
            }
            let local_message_seq = self
                .local_message_sync_start_seq(user_id, &conversation.conversation_id)
                .await?;
            if remote_target_seq > local_message_seq {
                message_sync_conversation_ids.push(conversation.conversation_id.clone());
            }
        }
        let mut before_save = std::collections::HashMap::new();
        for conversation in conversations.iter() {
            if let Ok(Some(prev)) = self
                .stores
                .conversations
                .get(&conversation.conversation_id)
                .await
            {
                before_save.insert(conversation.conversation_id.clone(), prev);
            }
        }
        for conversation in conversations.iter() {
            let previous_unread = before_save
                .get(&conversation.conversation_id)
                .map(|c| c.unread_count)
                .unwrap_or_default();
            if should_sync_messages_for_unread_delta(previous_unread, conversation.unread_count)
                && !message_sync_conversation_ids
                    .iter()
                    .any(|id| id == &conversation.conversation_id)
            {
                message_sync_conversation_ids.push(conversation.conversation_id.clone());
            }
        }
        // Core summaries may omit the business SDK's group profile. An
        // unread/read synchronization must not erase its projected name.
        for conversation in conversations.iter_mut() {
            display::retain_projected_group_name(
                conversation,
                before_save.get(&conversation.conversation_id),
            );
        }
        self.stores.conversations.save_batch(conversations).await?;
        self.reconcile_conversation_summaries(user_id, conversations, &before_save)
            .await
    }

    async fn reconcile_conversation_summaries(
        &self,
        user_id: &str,
        conversations: &[crate::domain::Conversation],
        before_save: &std::collections::HashMap<String, crate::domain::Conversation>,
    ) -> Result<()> {
        for conversation in conversations {
            if before_save
                .get(&conversation.conversation_id)
                .is_some_and(|previous| {
                    conversation.last_read_seq > previous.last_read_seq
                        || crate::domain::pending_read_seq(previous)
                            .is_some_and(|desired| desired <= conversation.last_read_seq)
                })
            {
                Self::apply_remote_read(
                    &self.stores,
                    user_id,
                    &conversation.conversation_id,
                    conversation.last_read_seq,
                    Some((conversation.max_seq, conversation.unread_count)),
                )
                .await?;
            }
            let previous_unread = before_save
                .get(&conversation.conversation_id)
                .map(|c| c.unread_count)
                .unwrap_or_default();
            if let Ok(Some(updated)) = self
                .stores
                .conversations
                .get(&conversation.conversation_id)
                .await
                && updated.unread_count != previous_unread
            {
                self.bus.emit(SdkEvent::Conversation(
                    ConversationEvent::UnreadCountChanged {
                        conversation_id: conversation.conversation_id.clone(),
                        unread_count: updated.unread_count,
                    },
                ));
            }
            if let Err(error) = self
                .stores
                .messages
                .reconcile_outgoing_read_by_peer_seq(
                    &conversation.conversation_id,
                    user_id,
                    conversation.peer_read_seq,
                )
                .await
            {
                tracing::warn!(
                    conversation_id = %conversation.conversation_id,
                    peer_read_seq = conversation.peer_read_seq,
                    error = %error,
                    "同步会话时修正对端已读位点失败"
                );
            }
        }
        Ok(())
    }

    async fn apply_conversation_identity_rewrite(
        &self,
        rewrite: &ConversationIdRewrite,
    ) -> Result<()> {
        if rewrite.from == rewrite.to {
            return Ok(());
        }
        let moved = self
            .stores
            .messages
            .rewrite_conversation_id(&rewrite.from, &rewrite.to)
            .await?;
        self.stores
            .conversations
            .merge_conversation_identity(&rewrite.from, &rewrite.to)
            .await?;
        if let Some(from_tombstone) = ConversationLocalLifecycle::read_tombstone(
            self.stores.cursors.as_ref(),
            &rewrite.from,
        )
        .await?
        {
            let merged = match ConversationLocalLifecycle::read_tombstone(
                self.stores.cursors.as_ref(),
                &rewrite.to,
            )
            .await?
            {
                Some(existing) => crate::domain::ConversationTombstone {
                    deleted_through_seq: existing
                        .deleted_through_seq
                        .max(from_tombstone.deleted_through_seq),
                    pending_server_clear: existing.pending_server_clear
                        || from_tombstone.pending_server_clear,
                    membership_revoked: existing.membership_revoked
                        || from_tombstone.membership_revoked,
                    deleted_at_ms: existing.deleted_at_ms.max(from_tombstone.deleted_at_ms),
                },
                None => from_tombstone,
            };
            ConversationLocalLifecycle::save_tombstone(
                self.stores.cursors.as_ref(),
                &rewrite.to,
                &merged,
            )
            .await?;
            ConversationLocalLifecycle::clear_tombstone(
                self.stores.cursors.as_ref(),
                &rewrite.from,
            )
            .await?;
        }
        tracing::info!(
            from = %rewrite.from,
            to = %rewrite.to,
            moved,
            "canonicalized conversation summary identity"
        );
        Ok(())
    }

    /// 增量页应用后的游标保存：**钳制到本地连续物化位点**（I1——游标不越过未落库消息）。
    /// 仅适用于"逐页增量"的真实会话消息游标；水位/检查点/快照建立型游标用
    /// [`Self::save_watermark_with_remote`]（钳制会把它们清零导致静默不保存）。
    pub async fn save_cursor_with_remote<F, Fut>(
        &self,
        user_id: &str,
        conversation_id: &str,
        last_seq: u64,
        proven_absent_seqs: &[u64],
        update_remote: F,
    ) -> Result<u64>
    where
        F: FnOnce(String, String, u64) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        // 连续性证明的下界（floor）：只需证明 (floor, last_seq] 窗口——
        // ① 旧游标保存时其下连续性已被证明（归纳）；② 清空水位/可见边界之下的消息本地**有意缺失**，
        //   从 0 证明会让清空过历史的会话游标永久卡死。
        // 同时把每页保存的扫描成本从 O(全历史) 降到 O(本页窗口)。
        let prior_cursor_seq = self
            .stores
            .cursors
            .get_conversation_cursor(user_id, conversation_id)
            .await?
            .map(|cursor| cursor.last_seq)
            .unwrap_or(0);
        let tombstone_floor = ConversationLocalLifecycle::read_tombstone(
            self.stores.cursors.as_ref(),
            conversation_id,
        )
        .await?
        .map_or(0, |tombstone| tombstone.deleted_through_seq);
        let cleared_floor = self
            .stores
            .conversations
            .get(conversation_id)
            .await?
            .map(|c| crate::domain::sync_visibility_floor(&c))
            .unwrap_or(0)
            .max(tombstone_floor);
        let floor_seq = prior_cursor_seq.max(cleared_floor);
        if last_seq <= floor_seq {
            // 不倒退：目标位点已被旧游标/清空水位覆盖。
            return Ok(floor_seq);
        }

        let safe_last_seq = self
            .local_materialized_contiguous_seq(
                conversation_id,
                last_seq,
                floor_seq,
                proven_absent_seqs,
            )
            .await?;
        if safe_last_seq < last_seq {
            tracing::warn!(
                user_id = %user_id,
                conversation_id = %conversation_id,
                requested_last_seq = last_seq,
                materialized_last_seq = safe_last_seq,
                floor_seq,
                "clamping conversation cursor to local materialized contiguous seq"
            );
        }
        if safe_last_seq <= floor_seq {
            return Ok(floor_seq);
        }
        self.persist_cursor_and_push_remote(user_id, conversation_id, safe_last_seq, update_remote)
            .await?;
        // 游标从 floor 推进到 safe_last_seq：其间每个 seq 刚刚逐个证明过。
        self.record_coverage(
            conversation_id,
            cursor_advance_range(floor_seq, safe_last_seq),
        )
        .await;
        Ok(safe_last_seq)
    }

    /// 水位/检查点型游标保存（**不做连续性钳制**）：
    /// - 伪 key（`__conversations__` 列表水位、`critical_event:*` 检查点）没有本地消息行，
    ///   连续性钳制恒为 0 → 会静默跳过保存；
    /// - 快照建立型游标（gap-too-large 切换、冷启 bundle）语义即"覆盖到水位、旧史 lazy backfill"，
    ///   本地只有最新一页，contiguous-from-0 必为 0。
    ///
    /// 语义正确性由调用方保证（快照/水位本身就是服务端权威）。
    pub async fn save_watermark_with_remote<F, Fut>(
        &self,
        user_id: &str,
        cursor_key: &str,
        last_seq: u64,
        update_remote: F,
    ) -> Result<()>
    where
        F: FnOnce(String, String, u64) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        if last_seq == 0 {
            return Ok(());
        }
        self.persist_cursor_and_push_remote(user_id, cursor_key, last_seq, update_remote)
            .await
    }

    /// 批量水位保存（本地半段）：一次批量写（SQLite=单事务）。
    /// 远端推送由调用方按需处理（消息游标走去抖队列，关键位点无远端）。
    pub async fn save_watermarks(&self, user_id: &str, entries: &[(String, u64)]) -> Result<()> {
        let now = self.clock.now_ms();
        let cursors: Vec<SyncCursorVo> = entries
            .iter()
            .map(|(cursor_key, last_seq)| SyncCursorVo {
                user_id: user_id.to_string(),
                conversation_id: cursor_key.clone(),
                last_seq: *last_seq,
                synced_at: now,
            })
            .collect();
        if cursors.is_empty() {
            return Ok(());
        }
        self.stores
            .cursors
            .save_conversation_cursors(&cursors)
            .await
    }

    pub(crate) async fn record_timeline_sync(
        &self,
        user_id: &str,
        scope: crate::domain::timeline::model::TimelineSyncScope<'_>,
        version: u64,
    ) -> Result<()> {
        self.stores
            .cursors
            .save_conversation_cursor(&SyncCursorVo {
                user_id: user_id.to_owned(),
                conversation_id: scope.checkpoint_key(),
                last_seq: version,
                synced_at: self.clock.now_ms(),
            })
            .await
    }

    async fn persist_cursor_and_push_remote<F, Fut>(
        &self,
        user_id: &str,
        cursor_key: &str,
        last_seq: u64,
        update_remote: F,
    ) -> Result<()>
    where
        F: FnOnce(String, String, u64) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        self.stores
            .cursors
            .save_conversation_cursor(&SyncCursorVo {
                user_id: user_id.to_string(),
                conversation_id: cursor_key.to_string(),
                last_seq,
                synced_at: self.clock.now_ms(),
            })
            .await?;
        if let Err(error) =
            update_remote(user_id.to_string(), cursor_key.to_string(), last_seq).await
        {
            tracing::warn!(
                user_id = %user_id,
                cursor_key = %cursor_key,
                error = %error,
                "update remote cursor failed"
            );
        }
        Ok(())
    }

    /// 本地物化连续位点：从 `target_seq` 向下扫描到 `floor_seq`（floor 之下的连续性由
    /// 上一次保存/清空语义保证，无需重证）。返回从 floor 起算的最大连续位点。
    /// `proven_absent_seqs`：skip/tombstone 或已应用事件所占的非消息位点。
    /// 本地永远不会有对应消息，因此它们与真实消息一样能构成连续性 —— 不算进来，
    /// 游标会永远停在第一个这类 seq 前面。
    async fn local_materialized_contiguous_seq(
        &self,
        conversation_id: &str,
        target_seq: u64,
        floor_seq: u64,
        proven_absent_seqs: &[u64],
    ) -> Result<u64> {
        if target_seq == 0 {
            return Ok(0);
        }
        let coverage = self
            .stores
            .conversations
            .get(conversation_id)
            .await?
            .map(|conversation| crate::domain::message_projection_coverage(&conversation))
            .transpose()?
            .unwrap_or_default();

        const PAGE_LIMIT: u32 = 512;
        let mut before_seq = target_seq.saturating_add(1);
        let mut seqs = Vec::new();
        loop {
            let page = self
                .stores
                .messages
                .get_by_conversation(conversation_id, before_seq, PAGE_LIMIT)
                .await?;
            if page.is_empty() {
                break;
            }
            let min_seq = page
                .iter()
                .map(|message| message.conversation_seq)
                .filter(|seq| *seq > 0)
                .min()
                .unwrap_or(0);
            let page_len = page.len();
            seqs.extend(
                page.into_iter()
                    .map(|message| message.conversation_seq)
                    .filter(|seq| coverage.range_containing(*seq).is_some()),
            );
            if min_seq <= floor_seq.saturating_add(1) || page_len < PAGE_LIMIT as usize {
                break;
            }
            before_seq = min_seq;
        }

        seqs.extend(
            proven_absent_seqs
                .iter()
                .copied()
                .filter(|seq| *seq > floor_seq && *seq <= target_seq),
        );

        seqs.sort_unstable();
        Ok(contiguous_message_seq(floor_seq, &seqs).min(target_seq))
    }

    /// 写入一段已证实区间。失败只告警：宁可漏标，漏标的代价是多一次回填。
    pub(crate) async fn record_coverage(&self, conversation_id: &str, range: Option<SeqRange>) {
        coverage::record_range(
            self.stores.timeline_coverage.as_ref(),
            conversation_id,
            range,
        )
        .await;
    }

    /// 回填页（`before = before_seq`）落库之后写入它证明的区间。
    pub(crate) async fn record_backfill_coverage(
        &self,
        conversation_id: &str,
        before_seq: u64,
        page: &SyncPage,
    ) {
        coverage::record_backfill_page(
            self.stores.timeline_coverage.as_ref(),
            conversation_id,
            before_seq,
            page,
        )
        .await;
    }
}

pub(crate) fn local_message_sync_start_seq(
    cursor_last_seq: u64,
    local_max_seq: u64,
    cleared_floor: u64,
) -> u64 {
    let materialized_seq = if cursor_last_seq == 0 || local_max_seq == 0 {
        0
    } else {
        cursor_last_seq.min(local_max_seq)
    };
    materialized_seq.max(cleared_floor)
}

fn remote_conversation_target_seq(conversation: &crate::domain::Conversation) -> u64 {
    let unread_tail_seq = conversation
        .last_read_seq
        .saturating_add(conversation.unread_count as u64);
    conversation
        .max_seq
        .max(unread_tail_seq)
        .max(conversation.visible_after_seq)
}

fn should_sync_messages_for_unread_delta(previous_unread: u32, next_unread: u32) -> bool {
    next_unread > previous_unread
}

/// 空 id 与用户收件箱不是会话；不得进入本地会话列表。
fn is_hidden_internal_conversation(conversation_id: &str) -> bool {
    conversation_id.trim().is_empty() || crate::domain::conversation::is_user_inbox(conversation_id)
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/sync/apply/tests.rs"]
mod tests;
