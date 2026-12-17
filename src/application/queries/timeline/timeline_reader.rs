//! 时间线读取：会话摘要、最近窗口与按区间、按 id 的本地读。
//!
//! 会话 Facade 与视图共用这一份读法；会话守卫由调用方套在外面。

use std::sync::Arc;

use crate::application::queries::timeline::timeline_window::unsent_rows_in_span;
use crate::application::queries::{ConversationViewAssembler, MessageViewAssembler};
use crate::domain::timeline::model::TimelineSyncScope;
use crate::domain::{
    BootstrapHomeTimelineRequest, ConversationTimelineSnapshot, ConversationView,
    HomeTimelineSnapshot, IMMessage, MessageKey, OpenConversationTimelineRequest, SyncCursorReader,
    TimelineCoverage, TimelineCoverageStore, TimelineFreshness, TimelineSyncState,
    normalized_conversation_limit, normalized_message_limit,
};
use crate::error::Result;

pub(crate) struct TimelineReader {
    view_assembler: Arc<ConversationViewAssembler>,
    message_view_assembler: Arc<MessageViewAssembler>,
    timeline_coverage: Arc<dyn TimelineCoverageStore>,
    cursors: Arc<dyn SyncCursorReader>,
}

impl TimelineReader {
    pub(crate) fn new(
        view_assembler: Arc<ConversationViewAssembler>,
        message_view_assembler: Arc<MessageViewAssembler>,
        timeline_coverage: Arc<dyn TimelineCoverageStore>,
        cursors: Arc<dyn SyncCursorReader>,
    ) -> Self {
        Self {
            view_assembler,
            message_view_assembler,
            timeline_coverage,
            cursors,
        }
    }

    pub(crate) async fn freshness(
        &self,
        user_id: Option<&str>,
        scope: TimelineSyncScope<'_>,
    ) -> Result<TimelineFreshness> {
        super::freshness::read_checkpoint(self.cursors.as_ref(), user_id, scope).await
    }

    pub(crate) async fn get(&self, conversation_id: &str) -> Result<Option<ConversationView>> {
        self.view_assembler.get(conversation_id).await
    }

    /// 批量获取会话（按 id 列表，不存在的跳过）
    pub(crate) async fn get_multiple(
        &self,
        conversation_ids: &[String],
    ) -> Result<Vec<ConversationView>> {
        self.view_assembler.get_multiple(conversation_ids).await
    }

    /// SDK 统一首页快照：会话查询会在仓储层修复本地消息投影，业务端无需自行回写 lastMessage。
    ///
    /// `total_unread` 按全部会话计（[`crate::domain::total_unread`]），先求和再截断首屏，不随首屏条数变化。
    pub(crate) async fn bootstrap_home(
        &self,
        request: BootstrapHomeTimelineRequest,
        user_id: Option<&str>,
    ) -> Result<HomeTimelineSnapshot> {
        // Capture the checkpoint before reading rows, so it cannot describe a later projection.
        let freshness = self.freshness(user_id, TimelineSyncScope::Home).await?;
        let mut conversations = self
            .view_assembler
            .list_summaries_by_query(&crate::domain::ConversationListQuery {
                include_archived: false,
                ..Default::default()
            })
            .await?;
        let total_unread = crate::domain::total_unread(&conversations);
        conversations.truncate(normalized_conversation_limit(request.conversation_limit) as usize);
        let conversations = self
            .view_assembler
            .hydrate_conversations(conversations)
            .await;
        Ok(HomeTimelineSnapshot {
            conversations,
            total_unread,
            sync_state: TimelineSyncState::LocalReady,
            freshness,
        })
    }

    /// SDK 统一会话快照：读取最近消息窗口，并依赖 conversation.get 的投影修复返回一致会话摘要。
    ///
    /// 窗口由新到旧取：比最高已证实 seq 新的行（刚由实时推送写入的头部未证实行）与待发送行照收，
    /// 其余的行必须落在接着最新的那一段已证实区间里，碰到区间外的行就停，不把隔着缺口的旧行
    /// 接到窗口下面。`has_more`（视图的 hasOlder）只由区间与窗口之下的本地行决定，不再按
    /// 「本地页装满没有」或「最旧一条是不是 seq 1」去猜。
    pub(crate) async fn open_timeline(
        &self,
        request: OpenConversationTimelineRequest,
    ) -> Result<ConversationTimelineSnapshot> {
        let conversation_id = request.conversation_id.trim();
        let limit = normalized_message_limit(request.message_limit) as usize;
        if conversation_id.is_empty() {
            return Ok(ConversationTimelineSnapshot {
                conversation: None,
                messages: Vec::new(),
                has_more: false,
                freshness: TimelineFreshness::default(),
            });
        }
        let unsent = self
            .message_view_assembler
            .local_unsent(conversation_id)
            .await?;
        // 多读一行：判断窗口之下本地还有没有行。失败行另按时间放，不占这一页的名额。
        let read_limit = (limit + 1 + unsent.len()) as u32;
        let mut rows = self
            .message_view_assembler
            .list(conversation_id, 0, read_limit)
            .await?;
        let conversation = self.view_assembler.get(conversation_id).await?;
        if self
            .pending_summary_is_ahead(conversation.as_ref(), &rows)
            .await?
        {
            rows = self
                .message_view_assembler
                .list(conversation_id, 0, read_limit)
                .await?;
        }
        let coverage = self
            .coverage_with_floor(conversation_id, conversation.as_ref())
            .await?;
        let highest = coverage.highest_proven_seq();
        let latest = coverage.latest_range();
        let mut messages = Vec::with_capacity(limit.min(rows.len()));
        let mut below = None;
        for row in rows {
            if row.is_local_unsent_for_timeline() {
                continue;
            }
            let seq = row.conversation_seq;
            let joins_latest =
                seq == 0 || seq > highest || latest.is_some_and(|range| range.contains(seq));
            if messages.len() == limit || !joins_latest {
                below = Some(row);
                break;
            }
            messages.push(row);
        }
        let has_more =
            window_has_older(&messages, below.is_some(), &coverage, conversation.as_ref());
        place_unsent(&mut messages, unsent, below.as_ref(), has_more);
        Ok(ConversationTimelineSnapshot {
            conversation,
            messages,
            has_more,
            freshness: TimelineFreshness::default(),
        })
    }

    async fn pending_summary_is_ahead(
        &self,
        conversation: Option<&ConversationView>,
        rows: &[IMMessage],
    ) -> Result<bool> {
        let Some(conversation) = conversation else {
            return Ok(false);
        };
        let (Some(id), Some(sender)) =
            (&conversation.last_message_id, &conversation.last_sender_id)
        else {
            return Ok(false);
        };
        if rows.iter().any(|row| {
            row.server_id == *id || (row.sender_id == *sender && row.client_msg_id == *id)
        }) {
            return Ok(false);
        }
        // The outbox commits the pending row and summary together, but the page was read first.
        Ok(self
            .message_view_assembler
            .get_by_key(&MessageKey {
                conversation_id: conversation.conversation_id.clone(),
                sender_id: sender.clone(),
                client_msg_id: id.clone(),
            })
            .await?
            .is_some_and(|row| row.local_state.is_local && row.conversation_seq == 0))
    }

    /// 已证实区间，并入会话的可见下限：本地清空水位与服务端历史可见起点之下没有可见消息。
    async fn coverage_with_floor(
        &self,
        conversation_id: &str,
        conversation: Option<&ConversationView>,
    ) -> Result<TimelineCoverage> {
        let floor = conversation
            .map(ConversationView::visibility_floor)
            .unwrap_or(0);
        Ok(self
            .timeline_coverage
            .coverage(conversation_id)
            .await?
            .with_visibility_floor(floor))
    }

    /// 往旧翻页用：会话摘要（本地投影）与并入可见下限后的已证实区间。
    pub(crate) async fn timeline_paging_state(
        &self,
        conversation_id: &str,
    ) -> Result<(Option<ConversationView>, TimelineCoverage)> {
        let conversation = self.view_assembler.get(conversation_id).await?;
        let coverage = self
            .coverage_with_floor(conversation_id, conversation.as_ref())
            .await?;
        Ok((conversation, coverage))
    }

    pub(crate) async fn hydrate_timeline_messages(
        &self,
        messages: &mut [crate::domain::IMMessage],
    ) -> Result<()> {
        self.message_view_assembler
            .hydrate_messages_for_view(messages)
            .await
    }

    /// 发送失败的本机行（见 [`unsent_rows_in_span`]），往旧翻页时按时间并入。
    pub(crate) async fn local_unsent(&self, conversation_id: &str) -> Result<Vec<IMMessage>> {
        self.message_view_assembler
            .local_unsent(conversation_id.trim())
            .await
    }

    /// 区间内读本地：seq 落在 `[from_seq, before_seq)` 的行，由新到旧最多 `limit` 行。
    /// 第二项说明这一段里本地是否还有更旧的行。区间之外的行一律不读——不越过缺口。
    pub(crate) async fn timeline_rows_in_range(
        &self,
        conversation_id: &str,
        from_seq: u64,
        before_seq: u64,
        limit: usize,
    ) -> Result<(Vec<IMMessage>, bool)> {
        let conversation_id = conversation_id.trim();
        let from_seq = from_seq.max(1);
        if conversation_id.is_empty() || before_seq <= from_seq || limit == 0 {
            return Ok((Vec::new(), false));
        }
        let rows = self
            .message_view_assembler
            .list(conversation_id, before_seq, limit as u32 + 1)
            .await?;
        let mut in_range = rows
            .into_iter()
            .filter(|message| (from_seq..before_seq).contains(&message.conversation_seq))
            .collect::<Vec<_>>();
        let more = in_range.len() > limit;
        in_range.truncate(limit);
        Ok((in_range, more))
    }

    /// 在窗口的 seq 范围内重读（事件触发的刷新）：seq 不小于 `oldest_seq` 的行与待发送行，
    /// 由新到旧最多 `limit` 行。窗口之下的行不读进来，所以重读不会改变 `has_more`，
    /// 除非窗口从旧的一端被截掉。
    pub(crate) async fn reload_timeline_window(
        &self,
        conversation_id: &str,
        oldest_seq: u64,
        limit: usize,
    ) -> Result<ConversationTimelineSnapshot> {
        let conversation_id = conversation_id.trim();
        let limit = limit.max(1);
        let unsent = self
            .message_view_assembler
            .local_unsent(conversation_id)
            .await?;
        let read_limit = limit.saturating_add(1 + unsent.len()) as u32;
        let mut rows = self
            .message_view_assembler
            .latest_window_through(conversation_id, oldest_seq, read_limit)
            .await?;
        let conversation = self.view_assembler.get(conversation_id).await?;
        if self
            .pending_summary_is_ahead(conversation.as_ref(), &rows)
            .await?
        {
            rows = self
                .message_view_assembler
                .latest_window_through(conversation_id, oldest_seq, read_limit)
                .await?;
        }
        let coverage = self
            .coverage_with_floor(conversation_id, conversation.as_ref())
            .await?;
        let mut messages = Vec::with_capacity(limit.min(rows.len()));
        let mut below = None;
        for row in rows {
            if row.is_local_unsent_for_timeline() {
                continue;
            }
            let seq = row.conversation_seq;
            if (seq != 0 && seq < oldest_seq) || messages.len() == limit {
                below = Some(row);
                break;
            }
            messages.push(row);
        }
        let has_more =
            window_has_older(&messages, below.is_some(), &coverage, conversation.as_ref());
        place_unsent(&mut messages, unsent, below.as_ref(), has_more);
        Ok(ConversationTimelineSnapshot {
            conversation,
            messages,
            has_more,
            freshness: TimelineFreshness::default(),
        })
    }

    /// 往新的方向在区间内读本地：seq 落在 `(after_seq, to_seq]` 的行，由旧到新最多 `limit` 行。
    /// 第二项说明这一段里本地是否还有更新的行。区间之外的行一律不读——不越过缺口。
    pub(crate) async fn timeline_rows_after(
        &self,
        conversation_id: &str,
        after_seq: u64,
        to_seq: u64,
        limit: usize,
    ) -> Result<(Vec<IMMessage>, bool)> {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() || to_seq <= after_seq || limit == 0 {
            return Ok((Vec::new(), false));
        }
        let rows = self
            .message_view_assembler
            .list_after(
                conversation_id,
                after_seq,
                u32::try_from(limit.saturating_add(1)).unwrap_or(u32::MAX),
            )
            .await?;
        let mut in_range = rows
            .into_iter()
            .filter(|message| {
                message.conversation_seq > after_seq && message.conversation_seq <= to_seq
            })
            .collect::<Vec<_>>();
        let more = in_range.len() > limit;
        in_range.truncate(limit);
        Ok((in_range, more))
    }

    /// 按 id 批量重读视图里的几行：有客户端 id 的按客户端 id 读（行键就是它，发送确认前后不变），
    /// 其余按服务端 id 读。投影与时间线读法相同；找不到的行不返回。
    pub(crate) async fn timeline_rows_by_id(
        &self,
        client_msg_ids: &[String],
        server_ids: &[String],
    ) -> Result<Vec<IMMessage>> {
        self.message_view_assembler
            .get_many(client_msg_ids, server_ids)
            .await
    }

    /// 定位用：按服务端 id 或客户端 id 找本地的一条消息。
    pub(crate) async fn find_message(&self, message_id: &str) -> Result<Option<IMMessage>> {
        let message_id = message_id.trim();
        if message_id.is_empty() {
            return Ok(None);
        }
        self.message_view_assembler.get_raw(message_id).await
    }
}

/// 窗口之下还有没有可见消息（视图的 hasOlder）：只由已证实区间与窗口之下的本地行决定。
/// 空窗口按会话已知的最新 seq（摘要 `max_seq` 与最高已证实 seq 取大）之上一位判断，
/// 所以会话 `max_seq` 不超过可见下限时为 false。
/// 把发送失败的行按 [`unsent_rows_in_span`] 放进窗口，再按时间线排好。窗口里没有已确认行时，
/// 以紧挨在下面的那一行（`below`）为界。
fn place_unsent(
    messages: &mut Vec<IMMessage>,
    unsent: Vec<IMMessage>,
    below: Option<&IMMessage>,
    has_older: bool,
) {
    let anchor = messages
        .iter()
        .filter(|message| message.conversation_seq > 0)
        .min_by(|left, right| IMMessage::compare_for_timeline_asc(left, right))
        .or(below)
        .cloned();
    messages.extend(unsent_rows_in_span(
        unsent,
        anchor.as_ref(),
        has_older,
        None,
    ));
    messages.sort_by(IMMessage::compare_for_timeline_asc);
}

pub(crate) fn window_has_older(
    messages: &[IMMessage],
    rows_below: bool,
    coverage: &TimelineCoverage,
    conversation: Option<&ConversationView>,
) -> bool {
    match messages
        .iter()
        .map(|message| message.conversation_seq)
        .filter(|seq| *seq > 0)
        .min()
    {
        Some(oldest) => coverage.has_older(oldest, rows_below),
        None => {
            let newest_known = conversation
                .map(|conversation| conversation.max_seq)
                .unwrap_or(0)
                .max(coverage.highest_proven_seq());
            coverage.has_older(newest_known.saturating_add(1), rows_below)
        }
    }
}
