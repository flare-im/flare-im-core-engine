//! 时间线视图测试的公共装置：脚本化的服务端、数存储读取次数的消息仓储、视图测试台，
//! 以及一个按 `view.updated` 应用规则维护宿主侧窗口的参考应用器。
//!
//! 服务端按真实语义回页：回填取 `before` 之前最新的一页可见消息、多取一条判断 `has_more`，
//! 落库后按同步适配器的规则写区间；向新取页取 `after` 之后的一页，写 `[after + 1, M]`，
//! 不碰同步游标。测试台每做完一步，都把这一步推出的全部更新应用到宿主侧窗口上，并断言它与
//! 视图持有的窗口逐行相同、版本号连续——核心产出的每个增量都要能照做。

use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use flare_im_core_protocol::common::{
    Message as ProtoMessage, MessageDeleteEvent, MessageRecallEvent, SendAck,
    SingleConversationSyncRes, SyncSliceItem, sync_slice_item::Payload as ItemPayload,
};
use tokio::sync::RwLock;

use super::TimelineReads;
use super::{ViewEngine, ViewRefreshPlan, view_refresh_plan};
use crate::application::commands::SyncApplyUseCase;
use crate::application::commands::notification::{
    NotificationHandlerRegistry, NotificationInboundPipeline,
};
use crate::application::commands::{EventDeduper, MessageDeduper};
use crate::application::queries::TimelineReader;
pub(super) use crate::application::queries::timeline::timeline_view_state::{
    TimelineApply, TimelineViewState,
};
use crate::application::queries::{ConversationViewAssembler, MessageViewAssembler};
use crate::domain::conversation::model::ConversationType;
use crate::domain::message::model::ReactionEntry;
use crate::domain::people::event::NameChange;
use crate::domain::sync::model::{
    SyncReason, SyncRunContext, SyncScope, SyncTrigger, SyncVisibility,
};
use crate::domain::sync::port::SessionSyncRunner;
use crate::domain::{
    Conversation, ConversationParticipant, IMMessage, LoadNewerTimelineViewRequest,
    LoadOlderTimelineViewRequest, MessageSearchQuery, OpenTimelineViewRequest, TimelineAnchor,
    TimelineViewPageResponse, TimelineViewRequest, TimelineViewSnapshot, ViewDelta, ViewSnapshot,
    ViewUpdate, ViewUpdateKind,
};
use crate::domain::{MessageReader, MessageStore, MessageWriter, SeqRange};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{EventBus, EventReceiver, MessageEvent, SdkEvent, SyncNotify, SyncPhase};
use crate::infrastructure::persistence::{StoreProvider, in_memory_im_provider};
use crate::runtime::session::CurrentUserIdStore;
use crate::runtime::session::guard::SessionGuard;
use crate::runtime::sync::scheduler::AttentionRegistry;

pub(super) const CONVERSATION: &str = "c1";

/// The media service a view prefetches through and the cache its rows read copies from.
pub(super) type TestMedia = (
    Arc<dyn crate::domain::media::port::MediaServiceAdapter>,
    Arc<dyn crate::domain::MediaCacheStore>,
);

type BoxFuture<'a, T> = Pin<Box<dyn std::future::Future<Output = Result<T>> + Send + 'a>>;
pub(super) type AfterBackfill = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

pub(super) fn proto(seq: u64) -> ProtoMessage {
    ProtoMessage {
        conversation_id: CONVERSATION.into(),
        server_id: format!("s{seq}"),
        client_msg_id: format!("m{seq}"),
        sender_id: "u2".into(),
        conversation_seq: seq,
        ..Default::default()
    }
}

pub(super) fn row(seq: u64) -> IMMessage {
    IMMessage::try_from(proto(seq)).unwrap()
}

pub(super) fn expand(ranges: &[[u64; 2]]) -> Vec<u64> {
    ranges.iter().flat_map(|[from, to]| *from..=*to).collect()
}

pub(super) fn seqs(from: u64, to: u64) -> Vec<u64> {
    (from..=to).collect()
}

/// 服务端收到的一次请求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Req {
    /// 回填：`before` 之前的一页。
    Before(u64, usize),
    /// 向新取页：`after` 之后的一页，不推进游标。
    After(u64, usize),
}

/// 模拟服务端：持有可见消息的 seq 段，按真实回填语义回页。
pub(super) struct ScriptedServer {
    visible: Vec<(u64, u64)>,
    max_seq: u64,
    pub offline: AtomicBool,
    /// 回页时说还有更早、却一条也不给（坏掉的服务端）。
    pub empty_pages_with_more: AtomicBool,
    /// Optional exact server pages, including proof-only pages and failures.
    pub backfill_pages: StdMutex<VecDeque<Result<SingleConversationSyncRes>>>,
    /// A deterministic concurrent local write just before a backfill answers.
    pub after_backfill: StdMutex<Option<AfterBackfill>>,
    /// Optional deterministic foreground synchronization work.
    pub foreground: StdMutex<Option<AfterBackfill>>,
    requests: StdMutex<Vec<Req>>,
    /// 推进游标的同步请求次数（视图不该发）。
    pub cursor_syncs: AtomicUsize,
    stores: StoreProvider,
    sync_apply: SyncApplyUseCase,
}

impl ScriptedServer {
    /// `before` 之前最新的 `limit` 条可见消息（由新到旧）与是否还有更早的。
    fn page_before(&self, before: u64, limit: usize) -> (Vec<u64>, bool) {
        let mut ranges = self.visible.clone();
        ranges.sort_by_key(|range| std::cmp::Reverse(range.1));
        let mut seqs = Vec::with_capacity(limit + 1);
        'ranges: for (from, to) in ranges {
            let top = to.min(before.saturating_sub(1));
            if top < from {
                continue;
            }
            for seq in (from..=top).rev() {
                seqs.push(seq);
                if seqs.len() > limit {
                    break 'ranges;
                }
            }
        }
        let has_more = seqs.len() > limit;
        seqs.truncate(limit);
        (seqs, has_more)
    }

    /// `after` 之后最旧的 `limit` 条可见消息（由旧到新）与是否还有更新的。
    fn page_after(&self, after: u64, limit: usize) -> (Vec<u64>, bool) {
        let mut seqs = (after.saturating_add(1)..=self.max_seq)
            .filter(|seq| self.is_visible(*seq))
            .take(limit + 1)
            .collect::<Vec<_>>();
        let has_more = seqs.len() > limit;
        seqs.truncate(limit);
        (seqs, has_more)
    }

    fn is_visible(&self, seq: u64) -> bool {
        self.visible.iter().any(|(a, b)| *a <= seq && seq <= *b)
    }

    pub fn visible_in(&self, from: u64, to: u64) -> Vec<u64> {
        (from..=to).filter(|seq| self.is_visible(*seq)).collect()
    }

    pub fn take_requests(&self) -> Vec<Req> {
        std::mem::take(&mut *self.requests.lock().unwrap())
    }

    fn check_online(&self) -> Result<()> {
        if self.offline.load(Ordering::SeqCst) {
            return Err(CoreSdkError::localized(ErrorCode::NetworkError, "offline"));
        }
        Ok(())
    }
}

impl SessionSyncRunner for ScriptedServer {
    fn request_message_sync(&self, _conversation_id: &str) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let hook = self.foreground.lock().unwrap().take();
            if let Some(hook) = hook {
                hook().await?;
            }
            Ok(())
        })
    }

    fn request_message_sync_from_seq(
        &self,
        _conversation_id: &str,
        _last_seq: u64,
        _limit: i32,
    ) -> BoxFuture<'_, ()> {
        self.cursor_syncs.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn request_message_backfill_before_seq(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: i32,
    ) -> BoxFuture<'_, bool> {
        let conversation_id = conversation_id.to_string();
        Box::pin(async move {
            let limit = limit.max(1) as usize;
            self.requests
                .lock()
                .unwrap()
                .push(Req::Before(before_seq, limit));
            let result = async {
                self.check_online()?;
                let scripted = self.backfill_pages.lock().unwrap().pop_front();
                let page = if let Some(page) = scripted {
                    page?
                } else {
                    let (seqs, has_more) = if self.empty_pages_with_more.load(Ordering::SeqCst) {
                        (Vec::new(), true)
                    } else {
                        self.page_before(before_seq, limit)
                    };
                    SingleConversationSyncRes {
                        conversation_id: conversation_id.clone(),
                        items: seqs
                            .iter()
                            .map(|seq| SyncSliceItem {
                                conversation_seq: *seq,
                                created_at: 0,
                                payload: Some(ItemPayload::Message(proto(*seq))),
                            })
                            .collect(),
                        has_more,
                        ..Default::default()
                    }
                };
                let rows = page
                    .items
                    .iter()
                    .filter_map(|item| match &item.payload {
                        Some(ItemPayload::Message(message)) => {
                            Some(IMMessage::try_from(message.clone()).unwrap())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                if !rows.is_empty() {
                    self.stores.messages.save_batch(&rows).await?;
                }
                self.sync_apply
                    .record_backfill_coverage(
                        &conversation_id,
                        before_seq,
                        &crate::domain::sync::SyncPage::from(&page),
                    )
                    .await;
                Ok(page.has_more)
            }
            .await;
            let hook = self.after_backfill.lock().unwrap().take();
            if let Some(hook) = hook {
                hook().await?;
            }
            result
        })
    }

    fn request_message_page_after_seq_detached(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: i32,
    ) -> BoxFuture<'_, bool> {
        let conversation_id = conversation_id.to_string();
        Box::pin(async move {
            let limit = limit.max(1) as usize;
            self.requests
                .lock()
                .unwrap()
                .push(Req::After(after_seq, limit));
            self.check_online()?;
            let (seqs, has_more) = self.page_after(after_seq, limit);
            let rows = seqs.iter().copied().map(row).collect::<Vec<_>>();
            if !rows.is_empty() {
                self.stores.messages.save_batch(&rows).await?;
            }
            // 连续同步页：服务端逐个 seq 补了 tombstone，证明到页内最后一条；没有更新的时到水位。
            let contiguous_to = if has_more {
                seqs.last().copied().unwrap_or(after_seq)
            } else {
                self.max_seq.max(after_seq)
            };
            if let Some(range) = SeqRange::new(after_seq.saturating_add(1), contiguous_to) {
                self.stores
                    .timeline_coverage
                    .add(&conversation_id, range)
                    .await?;
            }
            Ok(has_more)
        })
    }

    fn send_read_ack(&self, _conversation_id: &str, _read_seq: u64) -> BoxFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn request_participants_sync(
        &self,
        _conversation_id: &str,
        _limit: i32,
    ) -> BoxFuture<'_, Vec<ConversationParticipant>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// 视图读消息经过的仓储：转发给内存仓储，并数读了几次、读了哪些 id。
#[derive(Default)]
pub(super) struct ReadCounts {
    /// `get_by_conversation`（最新窗口、往旧翻页、范围重读）的次数。
    pub pages: AtomicUsize,
    /// `get_by_conversation_after`（往新）的次数。
    pub newer_pages: AtomicUsize,
    /// 按 id 读的次数与 id 总数。
    pub by_id_calls: AtomicUsize,
    pub by_id_ids: AtomicUsize,
    pub by_id_rows: AtomicUsize,
}

impl ReadCounts {
    pub fn reset(&self) {
        for counter in [
            &self.pages,
            &self.newer_pages,
            &self.by_id_calls,
            &self.by_id_ids,
            &self.by_id_rows,
        ] {
            counter.store(0, Ordering::SeqCst);
        }
    }

    pub fn get(counter: &AtomicUsize) -> usize {
        counter.load(Ordering::SeqCst)
    }
}

pub(super) struct CountingMessageStore {
    inner: Arc<dyn MessageStore>,
    pub counts: ReadCounts,
    /// Deterministic write/event between the initial read and view registration.
    pub after_read: StdMutex<Option<AfterBackfill>>,
}

impl CountingMessageStore {
    fn by_id(&self, ids: usize, rows: usize) {
        self.counts.by_id_calls.fetch_add(1, Ordering::SeqCst);
        self.counts.by_id_ids.fetch_add(ids, Ordering::SeqCst);
        self.counts.by_id_rows.fetch_add(rows, Ordering::SeqCst);
    }
}

#[async_trait]
impl MessageReader for CountingMessageStore {
    async fn get(&self, message_id: &str) -> Result<Option<IMMessage>> {
        let found = self.inner.get(message_id).await?;
        self.by_id(1, usize::from(found.is_some()));
        Ok(found)
    }

    async fn get_by_message_ids(&self, message_ids: &[String]) -> Result<Vec<IMMessage>> {
        let rows = self.inner.get_by_message_ids(message_ids).await?;
        self.by_id(message_ids.len(), rows.len());
        Ok(rows)
    }

    async fn get_by_client_msg_id(&self, client_msg_id: &str) -> Result<Option<IMMessage>> {
        let found = self.inner.get_by_client_msg_id(client_msg_id).await?;
        self.by_id(1, usize::from(found.is_some()));
        Ok(found)
    }

    async fn get_by_client_msg_ids(&self, client_msg_ids: &[String]) -> Result<Vec<IMMessage>> {
        let rows = self.inner.get_by_client_msg_ids(client_msg_ids).await?;
        self.by_id(client_msg_ids.len(), rows.len());
        Ok(rows)
    }

    async fn get_local_unsent(&self, conversation_id: &str) -> Result<Vec<IMMessage>> {
        self.inner.get_local_unsent(conversation_id).await
    }

    async fn get_by_conversation(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.counts.pages.fetch_add(1, Ordering::SeqCst);
        let rows = self
            .inner
            .get_by_conversation(conversation_id, before_seq, limit)
            .await?;
        let hook = self.after_read.lock().unwrap().take();
        if let Some(hook) = hook {
            hook().await?;
        }
        Ok(rows)
    }

    async fn get_by_conversation_after(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.counts.newer_pages.fetch_add(1, Ordering::SeqCst);
        self.inner
            .get_by_conversation_after(conversation_id, after_seq, limit)
            .await
    }

    async fn search(&self, keyword: &str, limit: u32) -> Result<Vec<IMMessage>> {
        self.inner.search(keyword, limit).await
    }

    async fn search_by_query(&self, query: &MessageSearchQuery) -> Result<Vec<IMMessage>> {
        self.inner.search_by_query(query).await
    }

    async fn search_in_conversation(
        &self,
        conversation_id: &str,
        keyword: &str,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.inner
            .search_in_conversation(conversation_id, keyword, limit)
            .await
    }
}

#[async_trait]
impl MessageWriter for CountingMessageStore {
    async fn save_batch(&self, messages: &[IMMessage]) -> Result<()> {
        self.inner.save_batch(messages).await
    }

    async fn save_one(&self, message: &IMMessage) -> Result<()> {
        self.inner.save_one(message).await
    }

    async fn update_status(
        &self,
        message_id: &str,
        status: crate::domain::message::model::MessageStatus,
    ) -> Result<u64> {
        self.inner.update_status(message_id, status).await
    }

    async fn update_content(&self, message_id: &str, new_content: Vec<u8>) -> Result<bool> {
        self.inner.update_content(message_id, new_content).await
    }

    async fn delete(&self, message_id: &str) -> Result<()> {
        self.inner.delete(message_id).await
    }

    async fn rewrite_conversation_id(
        &self,
        old_conversation_id: &str,
        new_conversation_id: &str,
    ) -> Result<u64> {
        self.inner
            .rewrite_conversation_id(old_conversation_id, new_conversation_id)
            .await
    }

    async fn update_after_ack(&self, client_msg_id: &str, message: &IMMessage) -> Result<()> {
        self.inner.update_after_ack(client_msg_id, message).await
    }
}

#[async_trait]
impl MessageStore for CountingMessageStore {
    async fn list_reactions(
        &self,
        message_ids: &[String],
    ) -> Result<HashMap<String, Vec<ReactionEntry>>> {
        self.inner.list_reactions(message_ids).await
    }
}

pub(super) struct Setup<'a> {
    pub page_size: u32,
    pub max_seq: u64,
    pub visible_after_seq: u64,
    pub server: &'a [[u64; 2]],
    pub local: &'a [[u64; 2]],
    pub coverage: &'a [[u64; 2]],
}

/// 视图当前窗口的可读形式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WindowState {
    /// 已发送行的 seq（时间线顺序）。
    pub seqs: Vec<u64>,
    /// 待发送行的行键（尾部）。
    pub pending: Vec<String>,
    pub has_older: bool,
    pub has_newer: bool,
    pub attached_to_latest: bool,
    pub anchor_key: Option<String>,
    pub revision: u64,
}

pub(super) struct Harness {
    pub view: ViewEngine,
    pub stores: StoreProvider,
    /// 视图所在的事件总线（端到端用例经它把名字变化送到视图的刷新任务）。
    pub bus: EventBus,
    pub server: Arc<ScriptedServer>,
    pub reads: Arc<CountingMessageStore>,
    view_id: StdMutex<String>,
    pub page_size: u32,
    events: tokio::sync::Mutex<EventReceiver>,
    pub host: StdMutex<TimelineViewState>,
    /// 本步推出的更新（每次 `settle` 清空）。
    pub updates: StdMutex<Vec<ViewUpdate>>,
}

impl Harness {
    pub async fn new(setup: Setup<'_>) -> Self {
        Self::with_media(setup, None).await
    }

    /// A view that prefetches the media its rows show through `media`, with rows that show the
    /// copies in `cache`.
    pub async fn with_media(setup: Setup<'_>, media: Option<TestMedia>) -> Self {
        Self::with_stores_and_media(setup, in_memory_im_provider(), media).await
    }

    /// The same view over another store, such as the SQLite adapter.
    pub async fn with_stores(setup: Setup<'_>, stores: StoreProvider) -> Self {
        Self::with_stores_and_media(setup, stores, None).await
    }

    async fn with_stores_and_media(
        setup: Setup<'_>,
        stores: StoreProvider,
        media: Option<TestMedia>,
    ) -> Self {
        stores
            .conversations
            .save_one(&Conversation {
                conversation_id: CONVERSATION.into(),
                channel_id: CONVERSATION.into(),
                conversation_type: ConversationType::Group,
                max_seq: setup.max_seq,
                visible_after_seq: setup.visible_after_seq,
                ..Default::default()
            })
            .await
            .unwrap();
        let rows = expand(setup.local).into_iter().map(row).collect::<Vec<_>>();
        if !rows.is_empty() {
            stores.messages.save_batch(&rows).await.unwrap();
        }
        for [from, to] in setup.coverage {
            stores
                .timeline_coverage
                .add(CONVERSATION, SeqRange::new(*from, *to).unwrap())
                .await
                .unwrap();
        }

        let bus = EventBus::new();
        let user: CurrentUserIdStore = Arc::new(RwLock::new("me".to_string()));
        // 身份缓存与成员昵称都在 stores 里：经扩展存储写入的名字，视图读得到。
        let profiles = stores.user_profiles_or_memory();
        let reads = Arc::new(CountingMessageStore {
            inner: stores.messages.clone(),
            counts: ReadCounts::default(),
            after_read: StdMutex::new(None),
        });
        let timeline = TimelineReads::new(
            Arc::new(TimelineReader::new(
                Arc::new(
                    ConversationViewAssembler::new(stores.conversations.clone(), profiles.clone())
                        .with_media_cache(media.as_ref().map(|(_, cache)| cache.clone())),
                ),
                Arc::new(
                    MessageViewAssembler::new(reads.clone(), profiles)
                        .with_member_names(stores.conversations.clone())
                        .with_media_cache(media.as_ref().map(|(_, cache)| cache.clone())),
                ),
                stores.timeline_coverage.clone(),
                stores.cursors.clone(),
            )),
            crate::runtime::session::account_operation(user, "conversation", None),
        );
        let sync_apply = SyncApplyUseCase::new(
            &crate::runtime::executor::PlatformClock,
            crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
            stores.store_ports(),
            bus.clone(),
            EventDeduper::new(Some(64)),
            NotificationInboundPipeline::new(
                Arc::new(NotificationHandlerRegistry::new()),
                MessageDeduper::new(Some(64)),
                bus.clone(),
            ),
        );
        let server = Arc::new(ScriptedServer {
            visible: setup.server.iter().map(|[from, to]| (*from, *to)).collect(),
            max_seq: setup.max_seq,
            offline: AtomicBool::new(false),
            empty_pages_with_more: AtomicBool::new(false),
            backfill_pages: StdMutex::new(VecDeque::new()),
            after_backfill: StdMutex::new(None),
            foreground: StdMutex::new(None),
            requests: StdMutex::new(Vec::new()),
            cursor_syncs: AtomicUsize::new(0),
            stores: stores.clone(),
            sync_apply,
        });
        let events = bus.subscribe_raw();
        let view = ViewEngine::new(
            timeline,
            Some(server.clone() as Arc<dyn SessionSyncRunner>),
            bus.clone(),
            AttentionRegistry::new(),
            media.map(|(service, _)| service),
        );
        Self {
            view,
            stores,
            bus,
            server,
            reads,
            view_id: StdMutex::new(String::new()),
            page_size: setup.page_size,
            events: tokio::sync::Mutex::new(events),
            host: StdMutex::new(TimelineViewState::default()),
            updates: StdMutex::new(Vec::new()),
        }
    }

    pub fn view_id(&self) -> String {
        self.view_id.lock().unwrap().clone()
    }

    async fn opened(&self, request: OpenTimelineViewRequest) -> Result<()> {
        let response = self.view.open_timeline(request).await?;
        let ViewSnapshot::Timeline(snapshot) = &response.snapshot else {
            panic!("a timeline view opens with a timeline snapshot");
        };
        *self.host.lock().unwrap() =
            TimelineViewState::from_snapshot(response.view_id.clone(), response.revision, snapshot);
        *self.view_id.lock().unwrap() = response.view_id;
        self.settle().await;
        Ok(())
    }

    pub async fn open(&self) {
        self.try_open().await.unwrap();
    }

    pub async fn try_open(&self) -> Result<()> {
        self.opened(OpenTimelineViewRequest {
            conversation_id: CONVERSATION.into(),
            message_limit: self.page_size,
            anchor: None,
        })
        .await
    }

    pub async fn open_around(&self, message_id: Option<&str>, seq: Option<u64>) -> Result<()> {
        self.opened(OpenTimelineViewRequest {
            conversation_id: CONVERSATION.into(),
            message_limit: self.page_size,
            anchor: Some(TimelineAnchor {
                message_id: message_id.map(str::to_string),
                seq,
            }),
        })
        .await
    }

    pub async fn load_older_page(&self) -> Result<TimelineViewPageResponse> {
        let outcome = self
            .view
            .load_older_timeline(LoadOlderTimelineViewRequest {
                view_id: self.view_id(),
                message_limit: self.page_size,
            })
            .await;
        self.settle().await;
        outcome
    }

    pub async fn load_older(&self) -> Result<u32> {
        self.load_older_page()
            .await
            .map(|response| response.loaded_count)
    }

    pub async fn load_newer(&self) -> Result<u32> {
        let outcome = self
            .view
            .load_newer_timeline(LoadNewerTimelineViewRequest {
                view_id: self.view_id(),
                message_limit: self.page_size,
            })
            .await;
        self.settle().await;
        outcome.map(|response| response.loaded_count)
    }

    pub async fn jump_to_latest(&self) -> TimelineViewPageResponse {
        let response = self
            .view
            .jump_to_latest_timeline(TimelineViewRequest {
                view_id: self.view_id(),
            })
            .await
            .unwrap();
        self.settle().await;
        response
    }

    /// 视图当前持有的窗口（seq 升序）与 hasOlder。
    pub async fn window(&self) -> (Vec<u64>, bool) {
        let state = self.state().await;
        (state.seqs, state.has_older)
    }

    pub async fn state(&self) -> WindowState {
        let view_id = self.view_id();
        let views = self.view.inner.views.read().await;
        let view = views.timelines.get(&view_id).expect("view is open");
        WindowState {
            seqs: view
                .window
                .messages
                .iter()
                .map(|message| message.conversation_seq)
                .filter(|seq| *seq > 0)
                .collect(),
            pending: view
                .window
                .messages
                .iter()
                .filter(|message| message.conversation_seq == 0)
                .map(IMMessage::row_key)
                .collect(),
            has_older: view.window.has_older,
            has_newer: view.window.has_newer(),
            attached_to_latest: view.window.attached_to_latest,
            anchor_key: view.window.anchor_key.clone(),
            revision: view.revision,
        }
    }

    pub async fn window_rows(&self) -> Vec<IMMessage> {
        let view_id = self.view_id();
        let views = self.view.inner.views.read().await;
        views
            .timelines
            .get(&view_id)
            .expect("view is open")
            .window
            .messages
            .clone()
    }

    pub async fn coverage(&self) -> Vec<[u64; 2]> {
        self.stores
            .timeline_coverage
            .coverage(CONVERSATION)
            .await
            .unwrap()
            .ranges()
            .iter()
            .map(|range| [range.from, range.to])
            .collect()
    }

    /// 取走这一步推出的更新，逐条应用到宿主侧窗口，并断言结果与视图的窗口相同。
    pub async fn settle(&self) {
        let view_id = self.view_id();
        let mut drained = Vec::new();
        {
            let mut events = self.events.lock().await;
            while let Ok(event) = events.try_recv() {
                if let SdkEvent::View(update) = event
                    && update.view_id == view_id
                {
                    drained.push(update);
                }
            }
        }
        for update in &drained {
            let applied = self.host.lock().unwrap().apply(update);
            assert_eq!(
                applied,
                TimelineApply::Applied,
                "revision {} must follow the applied one",
                update.revision
            );
        }
        self.updates.lock().unwrap().extend(drained);
        if view_id.is_empty() {
            return;
        }
        let views = self.view.inner.views.read().await;
        let Some(view) = views.timelines.get(&view_id) else {
            return;
        };
        let host = self.host.lock().unwrap();
        assert_eq!(host.revision, view.revision, "host revision");
        assert_eq!(
            serde_json::to_value(&host.rows).unwrap(),
            serde_json::to_value(&view.window.messages).unwrap(),
            "the host rows built from the updates equal the view window"
        );
        assert_eq!(host.has_older, view.window.has_older, "host hasOlder");
        assert_eq!(host.has_newer, view.window.has_newer(), "host hasNewer");
        assert_eq!(
            host.attached_to_latest, view.window.attached_to_latest,
            "host attachedToLatest"
        );
    }

    pub fn take_updates(&self) -> Vec<ViewUpdate> {
        std::mem::take(&mut *self.updates.lock().unwrap())
    }

    pub async fn refresh(&self, event: SdkEvent) {
        let plan = view_refresh_plan(&event).expect("the event refreshes views");
        self.view.refresh_open_views(plan).await;
        self.settle().await;
    }

    /// 名字投影的输入变了（资料、别名、成员昵称已写入存储）：按刷新任务的计划刷新打开的视图。
    pub async fn names_changed(&self, change: NameChange) {
        self.view
            .refresh_open_views(ViewRefreshPlan::names(change))
            .await;
        self.settle().await;
    }

    /// 一条实时推送：只落库，不写区间，经实时合并进窗口。
    pub async fn live_message(&self, seq: u64) {
        let message = row(seq);
        self.stores
            .messages
            .save_batch(std::slice::from_ref(&message))
            .await
            .unwrap();
        self.refresh(SdkEvent::Message(MessageEvent::Received {
            message: Box::new(message),
        }))
        .await;
    }

    /// 本机发出一条消息：发送队列先落库乐观行，再推 `ReceivedBatch`。
    pub async fn send(&self, client_msg_id: &str) {
        let mut message = IMMessage::try_from(ProtoMessage {
            conversation_id: CONVERSATION.into(),
            client_msg_id: client_msg_id.into(),
            sender_id: "me".into(),
            ..Default::default()
        })
        .unwrap();
        message.local_state.is_local = true;
        message.local_state.sending = true;
        message.local_state.sort_ts = 1;
        self.stores
            .messages
            .save_batch(std::slice::from_ref(&message))
            .await
            .unwrap();
        self.refresh(SdkEvent::Message(MessageEvent::ReceivedBatch {
            messages: vec![message],
        }))
        .await;
    }

    /// 发送确认：同一行拿到服务端 id 与 seq，再推 `SendAck`。
    pub async fn ack(&self, client_msg_id: &str, seq: u64) {
        let acked = IMMessage::try_from(ProtoMessage {
            conversation_id: CONVERSATION.into(),
            client_msg_id: client_msg_id.into(),
            server_id: format!("s{seq}"),
            sender_id: "me".into(),
            conversation_seq: seq,
            created_at: seq as i64,
            ..Default::default()
        })
        .unwrap();
        self.stores
            .messages
            .update_after_ack(client_msg_id, &acked)
            .await
            .unwrap();
        self.refresh(SdkEvent::Message(MessageEvent::SendAck {
            ack: Box::new(SendAck {
                conversation_id: CONVERSATION.into(),
                client_msg_id: client_msg_id.into(),
                ..Default::default()
            }),
        }))
        .await;
    }

    /// 一次同步证明 `[from, to]`：服务端可见的消息落库、写区间，同步完成后视图重读。
    pub async fn gap_filled(&self, from: u64, to: u64) {
        let rows = self
            .server
            .visible_in(from, to)
            .into_iter()
            .map(row)
            .collect::<Vec<_>>();
        if !rows.is_empty() {
            self.stores.messages.save_batch(&rows).await.unwrap();
        }
        self.stores
            .timeline_coverage
            .add(CONVERSATION, SeqRange::new(from, to).unwrap())
            .await
            .unwrap();
        self.refresh(sync_finished()).await;
    }

    pub async fn event(&self, kind: &str) {
        let event = match kind {
            "reaction" => SdkEvent::Message(MessageEvent::ReactionChanged {
                conversation_id: CONVERSATION.into(),
                server_msg_id: "s10".into(),
                user_id: "u2".into(),
                emoji: "+1".into(),
                action: 1,
            }),
            "recall" => SdkEvent::Message(MessageEvent::Recalled {
                conversation_id: CONVERSATION.into(),
                event: MessageRecallEvent::default(),
            }),
            "delete" => SdkEvent::Message(MessageEvent::Deleted {
                conversation_id: CONVERSATION.into(),
                event: MessageDeleteEvent::default(),
            }),
            "syncFinished" => sync_finished(),
            other => panic!("unknown event kind {other}"),
        };
        self.refresh(event).await;
    }
}

pub(super) fn sync_finished() -> SdkEvent {
    SdkEvent::Sync(SyncNotify::Finished {
        run: SyncRunContext::new(
            SyncTrigger::Manual,
            SyncScope::Global,
            SyncVisibility::Silent,
            SyncReason::UserRequested,
        ),
        phase: SyncPhase::Background,
    })
}
