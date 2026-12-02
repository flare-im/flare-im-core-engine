//! 群聊已读摘要：给视图里本人发出的群消息补上 `receipt.readSummary`（见 `crate::domain::message::model::receipt`）。
//!
//! 数据来自 Core 的已读摘要查询（[`ReadReceiptTransport`]）。规则：
//! - 时间线打开或发布新行时登记需要观察的消息。所有读取仅附带已有摘要；
//! - 按会话合并成批（每批至多 [`MAX_SUMMARY_BATCH`] 条，一轮至多 [`MAX_IDS_PER_PASS`] 条，新的优先），
//!   同一会话两次请求至少间隔 [`MIN_FETCH_INTERVAL_MS`]，在途时再来的需求等这一轮结束后合并再取；
//! - 超大群与非群聊：Core 回 `available: false`（成员数超过 [`LARGE_GROUP_MEMBERS`]），该会话
//!   [`UNAVAILABLE_TTL_MS`] 内不再请求，消息不带摘要；
//! - 增量刷新：群里的已读回执（`MessageEvent::ReadReceipt`）到达后，缓存里该会话 `seq <= read_seq`
//!   且仍有未读的本人消息标记过期，去抖 [`READ_EVENT_DEBOUNCE_MS`] 后重取；
//! - 取到的摘要有变化时发 `MessageEvent::ReadSummariesChanged`，打开的视图据此重读，增量带出新摘要；
//! - 失败：暂时性错误（网络、超时、限流、5xx）按间隔翻倍退避，至多 [`MAX_BACKOFF_MS`]；其余（无权限、
//!   不是成员、参数非法）该会话按不可用处理；
//! - 内存有界：至多 [`MAX_CONVERSATIONS`] 个会话、每会话 [`MAX_ENTRIES`] 条，按最近使用淘汰；换登录用户清空。
//!
//! 已读 / 未读成员名单（ReadReceiptSheet）走 [`ReadSummaryService::members`]，直接透传 Core 的分页，
//! 顺带用返回的摘要刷新缓存。
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use crate::domain::conversation::model::ConversationType;
use crate::domain::conversation::port::{
    ReadReceiptMembersPage, ReadReceiptMembersRequest, ReadReceiptTransport, ReadReceiptView,
};
use crate::domain::link::port::Clock;
use crate::domain::message::model::MessageStatus;
use crate::domain::session::port::{CurrentUser, TaskSpawner};
use crate::domain::{IMMessage, MessageReadSummary, ViewDelta, ViewSnapshot, ViewUpdate};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, SdkEvent};

/// 一次摘要请求的消息数上限（与 Core 一致）。
pub(crate) const MAX_SUMMARY_BATCH: usize = 50;
/// 一轮至多取的消息数（两批）。
pub(crate) const MAX_IDS_PER_PASS: usize = 100;
/// Core 不给摘要的群规模：在席成员超过它时 `available: false`。
pub(crate) const LARGE_GROUP_MEMBERS: u32 = 500;
/// 同一会话两次请求的最小间隔。
pub(crate) const MIN_FETCH_INTERVAL_MS: u64 = 2_000;
/// 已读回执到达后重取前的去抖。
pub(crate) const READ_EVENT_DEBOUNCE_MS: u64 = 800;
/// 缓存的摘要多久后视为过期（视图再次水合时重取）。
pub(crate) const SUMMARY_TTL_MS: u64 = 5 * 60_000;
/// 会话不可用（超大群、非群聊、无权）后多久内不再请求。
pub(crate) const UNAVAILABLE_TTL_MS: u64 = 10 * 60_000;
/// 暂时性失败的退避上限。
pub(crate) const MAX_BACKOFF_MS: u64 = 60_000;
pub(crate) const MAX_CONVERSATIONS: usize = 16;
pub(crate) const MAX_ENTRIES: usize = 1_000;
/// 待取集合上限，超出时丢最旧的（视图下次水合会再提）。
const MAX_WANTED: usize = 200;
/// 名单分页大小（与 Core 一致：默认 50，最大 200）。
const DEFAULT_MEMBERS_LIMIT: u32 = 50;
const MAX_MEMBERS_LIMIT: u32 = 200;

#[derive(Debug, Clone, Copy)]
struct Cached {
    seq: u64,
    /// `None`：Core 没有给它（不是本人的、已撤回删除的），不再取。
    summary: Option<MessageReadSummary>,
    fetched_at_ms: u64,
    stale: bool,
    used_at_ms: u64,
}

#[derive(Default)]
struct ConversationState {
    entries: HashMap<String, Cached>,
    /// 待取：server id → seq（新的优先取）。
    wanted: BTreeMap<String, u64>,
    unavailable_until_ms: u64,
    in_flight: bool,
    /// 下一次最早可请求的时刻（间隔与退避）。
    not_before_ms: u64,
    /// 已排了一次延迟的请求。
    armed: bool,
    failures: u32,
    used_at_ms: u64,
}

impl ConversationState {
    fn want(&mut self, server_id: &str, seq: u64) {
        self.wanted.insert(server_id.to_owned(), seq);
        while self.wanted.len() > MAX_WANTED {
            let oldest = self
                .wanted
                .iter()
                .min_by_key(|(_, seq)| **seq)
                .map(|(id, _)| id.clone());
            match oldest {
                Some(id) => self.wanted.remove(&id),
                None => break,
            };
        }
    }
    /// 本轮要取的：新的（seq 大的）优先，至多 [`MAX_IDS_PER_PASS`] 条。
    fn take_pass(&mut self) -> Vec<(String, u64)> {
        let mut wanted: Vec<(String, u64)> = std::mem::take(&mut self.wanted).into_iter().collect();
        wanted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let rest = wanted.split_off(wanted.len().min(MAX_IDS_PER_PASS));
        self.wanted.extend(rest);
        wanted
    }
    fn trim(&mut self) {
        if self.entries.len() <= MAX_ENTRIES {
            return;
        }
        let mut by_use: Vec<(u64, u64, String)> = self
            .entries
            .iter()
            .map(|(id, e)| (e.used_at_ms, e.seq, id.clone()))
            .collect();
        by_use.sort();
        for (_, _, id) in by_use.into_iter().take(self.entries.len() - MAX_ENTRIES) {
            self.entries.remove(&id);
        }
    }
}

#[derive(Default)]
struct State {
    user: String,
    conversations: HashMap<String, ConversationState>,
}

impl State {
    fn for_user(&mut self, user: &str) -> &mut Self {
        if self.user != user {
            self.user = user.to_owned();
            self.conversations.clear();
        }
        self
    }
    fn conversation(&mut self, conversation_id: &str, now: u64) -> Option<&mut ConversationState> {
        if !self.conversations.contains_key(conversation_id)
            && self.conversations.len() >= MAX_CONVERSATIONS
        {
            let oldest = self
                .conversations
                .iter()
                .filter(|(_, c)| !c.in_flight && !c.armed)
                .min_by_key(|(_, c)| c.used_at_ms)
                .map(|(id, _)| id.clone())?;
            self.conversations.remove(&oldest);
        }
        let conversation = self
            .conversations
            .entry(conversation_id.to_owned())
            .or_default();
        conversation.used_at_ms = now;
        Some(conversation)
    }
}

pub(crate) struct ReadSummaryService {
    clock: &'static dyn Clock,
    tasks: &'static dyn TaskSpawner,
    transport: Arc<dyn ReadReceiptTransport>,
    bus: EventBus,
    current_user: Arc<dyn CurrentUser>,
    state: Mutex<State>,
    /// 自身的弱引用，后台任务用它回到服务（服务释放后任务自然结束）。
    me: Weak<ReadSummaryService>,
}

/// 视图里需要摘要的消息：群聊、本人发出、已有服务端 id 与序号、未撤回未删除。
fn wants_summary(message: &IMMessage, user: &str) -> bool {
    message.conversation_type == ConversationType::Group
        && !user.is_empty()
        && message.sender_id == user
        && !message.server_id.trim().is_empty()
        && message.conversation_seq > 0
        && !message.is_recalled
        && message.status != MessageStatus::Recalled
        && message.status != MessageStatus::Deleted
}

fn http_status(error: &CoreSdkError) -> Option<u16> {
    match error {
        CoreSdkError::Localized {
            params: Some(params),
            ..
        } => params.get("httpStatus").and_then(|s| s.parse().ok()),
        _ => None,
    }
}
/// 暂时性失败：传输失败（无 HTTP 状态）、限流、5xx。
fn is_transient(error: &CoreSdkError) -> bool {
    match http_status(error) {
        Some(status) => status == 429 || status >= 500,
        None => !matches!(
            error.code(),
            Some(
                ErrorCode::InvalidParameter
                    | ErrorCode::PermissionDenied
                    | ErrorCode::NotConnected
                    | ErrorCode::MessageNotFound
            )
        ),
    }
}

impl ReadSummaryService {
    pub(crate) fn new(
        clock: &'static dyn Clock,
        tasks: &'static dyn TaskSpawner,
        transport: Arc<dyn ReadReceiptTransport>,
        bus: EventBus,
        current_user: Arc<dyn CurrentUser>,
    ) -> Arc<Self> {
        let service = Arc::new_cyclic(|me| Self {
            clock,
            tasks,
            transport,
            bus: bus.clone(),
            current_user,
            state: Mutex::new(State::default()),
            me: me.clone(),
        });
        service.listen_read_receipts(bus);
        service
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 在打开窗口和发布窗口行时登记可见消息，每个会话合并一次请求。
    pub(crate) async fn observe<'a>(&self, messages: impl Iterator<Item = &'a IMMessage>) {
        let user = self.current_user.current_user_id().await.trim().to_owned();
        if user.is_empty() {
            return;
        }
        let now = self.clock.now_ms();
        let mut schedule = Vec::new();
        {
            let mut state = self.state();
            let state = state.for_user(&user);
            for message in messages {
                if !wants_summary(message, &user) {
                    continue;
                }
                let Some(conversation) = state.conversation(&message.conversation_id, now) else {
                    continue;
                };
                if conversation.unavailable_until_ms > now {
                    continue;
                }
                let server_id = message.server_id.trim().to_owned();
                let cached = conversation.entries.get_mut(&server_id);
                let fresh = match cached {
                    Some(cached) => {
                        cached.used_at_ms = now;
                        !cached.stale && now.saturating_sub(cached.fetched_at_ms) < SUMMARY_TTL_MS
                    }
                    None => false,
                };
                if !fresh {
                    conversation.want(&server_id, message.conversation_seq);
                    if !schedule.contains(&message.conversation_id) {
                        schedule.push(message.conversation_id.clone());
                    }
                }
            }
        }
        for conversation_id in schedule {
            self.schedule(&conversation_id, &user, 0);
        }
    }

    /// 排一次该会话的请求：在途时等它结束；太早时延迟到可请求的时刻；`after_ms` 是额外的去抖。
    fn schedule(&self, conversation_id: &str, user: &str, after_ms: u64) {
        let now = self.clock.now_ms();
        let wait = {
            let mut state = self.state();
            if state.user != user {
                return;
            }
            let Some(conversation) = state.conversations.get_mut(conversation_id) else {
                return;
            };
            if conversation.in_flight || conversation.armed || conversation.wanted.is_empty() {
                return;
            }
            conversation.armed = true;
            conversation.not_before_ms.saturating_sub(now).max(after_ms)
        };
        let me = self.me.clone();
        let conversation_id = conversation_id.to_owned();
        let user = user.to_owned();
        let clock = self.clock;
        self.tasks.detach(Box::pin(async move {
            if wait > 0 {
                clock.sleep(Duration::from_millis(wait)).await;
            }
            if let Some(me) = me.upgrade() {
                me.run_pass(&conversation_id, &user).await;
            }
        }));
    }

    async fn run_pass(&self, conversation_id: &str, user: &str) {
        let pass = {
            let mut state = self.state();
            if state.user != user {
                return;
            }
            let Some(conversation) = state.conversations.get_mut(conversation_id) else {
                return;
            };
            conversation.armed = false;
            if conversation.in_flight {
                return;
            }
            let pass = conversation.take_pass();
            if pass.is_empty() {
                return;
            }
            conversation.in_flight = true;
            pass
        };
        let mut changed: Vec<String> = Vec::new();
        let mut outcome: std::result::Result<(), CoreSdkError> = Ok(());
        let mut unavailable = false;
        for batch in pass.chunks(MAX_SUMMARY_BATCH) {
            let ids: Vec<String> = batch.iter().map(|(id, _)| id.clone()).collect();
            match self.transport.summaries(conversation_id, &ids).await {
                Ok(page) if !page.available => {
                    unavailable = true;
                    break;
                }
                Ok(page) => {
                    let found: HashMap<String, MessageReadSummary> =
                        page.summaries.into_iter().collect();
                    changed.extend(self.store(conversation_id, user, batch, &found));
                }
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        let now = self.clock.now_ms();
        {
            let mut state = self.state();
            if state.user != user {
                return;
            }
            let Some(conversation) = state.conversations.get_mut(conversation_id) else {
                return;
            };
            conversation.in_flight = false;
            match outcome {
                _ if unavailable => {
                    conversation.unavailable_until_ms = now + UNAVAILABLE_TTL_MS;
                    conversation.wanted.clear();
                    changed.extend(
                        conversation
                            .entries
                            .iter()
                            .filter(|(_, e)| e.summary.is_some())
                            .map(|(id, _)| id.clone()),
                    );
                    conversation.entries.clear();
                }
                Ok(()) => {
                    conversation.failures = 0;
                    conversation.not_before_ms = now + MIN_FETCH_INTERVAL_MS;
                }
                Err(error) if is_transient(&error) => {
                    conversation.failures = conversation.failures.saturating_add(1);
                    let backoff = MIN_FETCH_INTERVAL_MS
                        .saturating_mul(1 << conversation.failures.min(8))
                        .min(MAX_BACKOFF_MS);
                    conversation.not_before_ms = now + backoff;
                    // What this pass took goes back to be tried again.
                    for (id, seq) in &pass {
                        conversation.want(id, *seq);
                    }
                    tracing::debug!(target: "flare_sdk.read_receipt", %error, conversation_id, "read summaries failed; backing off");
                }
                Err(error) => {
                    tracing::debug!(target: "flare_sdk.read_receipt", %error, conversation_id, "read summaries refused; conversation skipped");
                    conversation.unavailable_until_ms = now + UNAVAILABLE_TTL_MS;
                    conversation.wanted.clear();
                }
            }
        }
        if !changed.is_empty() {
            changed.sort();
            changed.dedup();
            self.bus
                .emit(SdkEvent::Message(MessageEvent::ReadSummariesChanged {
                    conversation_id: conversation_id.to_owned(),
                    message_ids: changed,
                }));
        }
        self.schedule(conversation_id, user, 0);
    }

    /// 写入一批结果；返回摘要变了的消息。
    fn store(
        &self,
        conversation_id: &str,
        user: &str,
        batch: &[(String, u64)],
        found: &HashMap<String, MessageReadSummary>,
    ) -> Vec<String> {
        let now = self.clock.now_ms();
        let mut state = self.state();
        if state.user != user {
            return Vec::new();
        }
        let Some(conversation) = state.conversation(conversation_id, now) else {
            return Vec::new();
        };
        let mut changed = Vec::new();
        for (id, seq) in batch {
            let summary = found
                .get(id)
                .copied()
                .filter(MessageReadSummary::is_displayable);
            let previous = conversation.entries.insert(
                id.clone(),
                Cached {
                    seq: *seq,
                    summary,
                    fetched_at_ms: now,
                    stale: false,
                    used_at_ms: now,
                },
            );
            if previous.and_then(|p| p.summary) != summary {
                changed.push(id.clone());
            }
        }
        conversation.trim();
        changed
    }

    /// 已读回执到达：该会话缓存里 `seq <= read_seq`、仍有未读的本人消息过期并去抖重取。
    pub(crate) fn on_read_receipt(&self, conversation_id: &str, reader: &str, read_seq: u64) {
        let user = {
            let mut state = self.state();
            if state.user.is_empty() || reader == state.user || read_seq == 0 {
                return;
            }
            let user = state.user.clone();
            let Some(conversation) = state.conversations.get_mut(conversation_id) else {
                return;
            };
            if conversation.unavailable_until_ms > self.clock.now_ms() {
                return;
            }
            let stale: Vec<(String, u64)> = conversation
                .entries
                .iter_mut()
                .filter(|(_, e)| e.seq <= read_seq && e.summary.is_some_and(|s| s.unread_count > 0))
                .map(|(id, e)| {
                    e.stale = true;
                    (id.clone(), e.seq)
                })
                .collect();
            if stale.is_empty() {
                return;
            }
            for (id, seq) in stale {
                conversation.want(&id, seq);
            }
            user
        };
        self.schedule(conversation_id, &user, READ_EVENT_DEBOUNCE_MS);
    }

    fn listen_read_receipts(&self, bus: EventBus) {
        let service = self.me.clone();
        let mut events = bus.subscribe_shared_raw();
        self.tasks.detach(Box::pin(async move {
            while let Ok(event) = events.recv().await {
                let Some(service) = service.upgrade() else {
                    break;
                };
                match event.event() {
                    SdkEvent::Message(MessageEvent::ReadReceipt {
                        conversation_id,
                        event,
                    }) => {
                        service.on_read_receipt(conversation_id, &event.user_id, event.read_seq);
                    }
                    SdkEvent::View(ViewUpdate {
                        snapshot: Some(ViewSnapshot::Timeline(snapshot)),
                        ..
                    }) => {
                        service.observe(snapshot.messages.iter()).await;
                    }
                    SdkEvent::View(ViewUpdate {
                        delta:
                            Some(ViewDelta::Timeline {
                                prepend,
                                append,
                                upsert,
                                ..
                            }),
                        ..
                    }) => {
                        service
                            .observe(prepend.iter().chain(append).chain(upsert))
                            .await;
                    }
                    _ => {}
                }
            }
        }));
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl ReadReceiptView for ReadSummaryService {
    /// 给消息带上当前账号的缓存摘要。
    async fn decorate(&self, messages: &mut [IMMessage]) {
        let user = self.current_user.current_user_id().await;
        let user = user.trim();
        let state = self.state();
        if state.user != user {
            return;
        }
        let now = self.clock.now_ms();
        for message in messages
            .iter_mut()
            .filter(|message| wants_summary(message, user))
        {
            let summary = state
                .conversations
                .get(&message.conversation_id)
                .filter(|conversation| conversation.unavailable_until_ms <= now)
                .and_then(|conversation| conversation.entries.get(message.server_id.trim()))
                .and_then(|cached| cached.summary);
            message.set_read_summary(summary);
        }
    }

    /// 已读 / 未读成员的一页（ReadReceiptSheet）。返回的摘要顺带刷新缓存。
    async fn members(
        &self,
        mut request: ReadReceiptMembersRequest,
    ) -> Result<ReadReceiptMembersPage> {
        let user = self.current_user.current_user_id().await.trim().to_owned();
        if user.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "sdk.read_receipt.session_required",
            ));
        }
        let valid_id = |id: &str| {
            !id.trim().is_empty()
                && id.len() <= 256
                && !id.chars().any(|c| c.is_control() || c.is_whitespace())
        };
        if !valid_id(&request.conversation_id)
            || !valid_id(&request.server_msg_id)
            || request
                .cursor
                .as_deref()
                .is_some_and(|c| c.len() > 512 || c.chars().any(char::is_control))
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.read_receipt.invalid_request",
            ));
        }
        request.limit = Some(
            request
                .limit
                .unwrap_or(DEFAULT_MEMBERS_LIMIT)
                .clamp(1, MAX_MEMBERS_LIMIT),
        );
        let page = self.transport.members(&request).await?;
        if let Some(summary) = page.summary.filter(|_| page.available) {
            let seq = {
                let state = self.state();
                state
                    .conversations
                    .get(&request.conversation_id)
                    .and_then(|c| c.entries.get(&request.server_msg_id))
                    .map(|e| e.seq)
            };
            if let Some(seq) = seq {
                let found = HashMap::from([(request.server_msg_id.clone(), summary)]);
                let changed = self.store(
                    &request.conversation_id,
                    &user,
                    &[(request.server_msg_id.clone(), seq)],
                    &found,
                );
                if !changed.is_empty() {
                    self.bus
                        .emit(SdkEvent::Message(MessageEvent::ReadSummariesChanged {
                            conversation_id: request.conversation_id.clone(),
                            message_ids: changed,
                        }));
                }
            }
        }
        Ok(page)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../tests/unit/runtime/conversation/read_summaries/tests.rs"]
mod tests;
