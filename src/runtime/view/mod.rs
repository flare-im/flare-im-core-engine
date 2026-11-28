//! 核心可观察视图：时间线与会话列表。
//!
//! 时间线视图持有窗口（哪些行、顺序、往旧往新还有没有、是否接在最新），决定何时读本地、何时
//! 向服务端回填、何时跨不过缺口，并推出可以照做的增量。所有更新只经 `view.updated` 事件发出，
//! 每次更新视图的版本号加 1；op 的返回值只说「包含这一页的是版本几」。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::{RwLock, mpsc::error::TryRecvError};

use crate::domain::people::event::NameChange;
use crate::domain::sync::port::SessionSyncRunner;
use crate::domain::{
    BootstrapHomeTimelineRequest, CloseViewRequest, CloseViewResponse, Conversation,
    HomeTimelineSnapshot, IMMessage, LoadNewerTimelineViewRequest, LoadOlderTimelineViewRequest,
    OpenConversationListViewRequest, OpenConversationTimelineRequest, OpenTimelineViewRequest,
    TimelineAnchor, TimelineViewPageResponse, TimelineViewRequest, ViewDelta, ViewDeltaKind,
    ViewDeltaOp, ViewOpenResponse, ViewSnapshot, ViewUpdate, ViewUpdateKind,
    normalized_conversation_limit, normalized_message_limit,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{ConversationEvent, EventBus, MessageEvent, SdkEvent, SyncNotify};
use crate::runtime::executor::BackgroundTask;
use crate::runtime::executor::delay;
use crate::runtime::executor::{spawn_background, spawn_background_task};
use crate::runtime::sync::scheduler::AttentionRegistry;

use crate::application::queries::timeline::timeline_window::{
    CompareRows, MAX_TIMELINE_WINDOW_MESSAGES, TimelineChange, TimelineWindow, append_newer,
    apply_reread_rows, json_changed, merge_live, prepend_older, timeline_change,
};
use crate::application::queries::timeline::view_refresh::{
    MessageRef, ViewRefreshPlan, ViewRefreshTarget, conversation_list_view_update, keyed_delta_ops,
    view_refresh_plan,
};

mod reads;
mod refresh;

pub(crate) use reads::TimelineReads;

const VIEW_REFRESH_DEBOUNCE: Duration = Duration::from_millis(40);
const MAX_TIMELINE_VIEWS: usize = 8;
const MAX_CONVERSATION_LIST_VIEWS: usize = 2;

/// 一次往旧或往新翻页最多向服务端要几次：正常一次就够（服务端回满一页或到达端点），多的只是兜底。
const MAX_FETCHES_PER_PAGE: usize = 3;

#[derive(Clone)]
pub(crate) struct ViewEngine {
    session_guard: crate::runtime::session_guard::SessionGuard,
    inner: Arc<ViewEngineInner>,
}

struct ViewEngineInner {
    timeline: TimelineReads,
    session_sync: Option<Arc<dyn SessionSyncRunner>>,
    bus: EventBus,
    /// 共享注意力：打开时间线即把该会话标为前台，收敛（重连/后台补齐）优先该会话——秒展示。
    attention: AttentionRegistry,
    /// I5：前台定向补拉的 single-flight（同会话在途去重）。
    foreground_pull: ForegroundPullGuard,
    views: RwLock<ViewRegistrations>,
    next_id: AtomicU64,
    refresh_worker: Mutex<Option<BackgroundTask>>,
}

/// I5：前台定向补拉守卫——同会话在途只允许一个补拉，完成后释放。
/// 与批量收敛的重叠由应用侧幂等（LWW + converger 去重）兜底；本守卫消灭的是重复网络往返。
#[derive(Default)]
struct ForegroundPullGuard {
    in_flight: Mutex<HashSet<String>>,
}

impl ForegroundPullGuard {
    /// 占用该会话的在途名额；已在途返回 false（调用方跳过本次补拉）。
    fn try_begin(&self, conversation_id: &str) -> bool {
        self.lock().insert(conversation_id.to_string())
    }

    fn finish(&self, conversation_id: &str) {
        self.lock().remove(conversation_id);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for ViewEngineInner {
    fn drop(&mut self) {
        if let Ok(worker) = self.refresh_worker.get_mut()
            && let Some(worker) = worker.take()
        {
            worker.abort();
        }
    }
}

#[derive(Default)]
struct ViewRegistrations {
    timelines: HashMap<String, TimelineViewRegistration>,
    conversation_lists: HashMap<String, ConversationListViewRegistration>,
}

struct TimelineViewRegistration {
    /// 页大小（打开时的 `messageLimit`，往旧往新翻页没给时也用它）。
    page_size: u32,
    order: u64,
    revision: u64,
    window: TimelineWindow,
    cached_open: bool,
}

struct ConversationListViewRegistration {
    request: OpenConversationListViewRequest,
    order: u64,
    revision: u64,
    last_snapshot: HomeTimelineSnapshot,
}

impl ViewRegistrations {
    /// 同一会话打开两个视图时，后打开的替换先打开的。
    fn insert_timeline(&mut self, view_id: String, registration: TimelineViewRegistration) -> bool {
        let conversation_id = registration.window.conversation_id.clone();
        if self.timelines.values().any(|view| {
            view.window.conversation_id == conversation_id && view.order > registration.order
        }) {
            return false;
        }
        self.timelines
            .retain(|_, view| view.window.conversation_id != conversation_id);
        self.timelines.insert(view_id.clone(), registration);
        evict_oldest(&mut self.timelines, MAX_TIMELINE_VIEWS);
        self.timelines.contains_key(&view_id)
    }

    fn insert_conversation_list(
        &mut self,
        view_id: String,
        registration: ConversationListViewRegistration,
    ) {
        self.conversation_lists.insert(view_id, registration);
        evict_oldest(&mut self.conversation_lists, MAX_CONVERSATION_LIST_VIEWS);
    }
}

trait OrderedViewRegistration {
    fn order(&self) -> u64;
}

impl OrderedViewRegistration for TimelineViewRegistration {
    fn order(&self) -> u64 {
        self.order
    }
}

impl OrderedViewRegistration for ConversationListViewRegistration {
    fn order(&self) -> u64 {
        self.order
    }
}

fn evict_oldest<T: OrderedViewRegistration>(views: &mut HashMap<String, T>, limit: usize) {
    while views.len() > limit {
        let Some(oldest_id) = views
            .iter()
            .min_by_key(|(_, view)| view.order())
            .map(|(view_id, _)| view_id.clone())
        else {
            return;
        };
        views.remove(&oldest_id);
    }
}

/// 往旧或往新翻到的一页，与翻页途中回填 / 向新取页失败时的错误。
///
/// 失败前已经读到的行都在连续区间内（区间证明了它们与窗口之间没有别的消息），先并入窗口，
/// 再在缺口处把错误交给宿主（Kit 显示 `olderError` / `newerError` 与重试）。
struct PageRead {
    messages: Vec<IMMessage>,
    /// This page starts below an unfilled gap. Show it as a separate cached
    /// window so paging forward can still fill the gap when the link returns.
    detached: bool,
    /// 往旧：窗口之下还有没有；往新不用。
    has_older: bool,
    /// 往新：接上了最新（`messages` 之后再并入 `head` 里的头部未证实行与待发送行）。
    reached_latest: bool,
    head: Vec<IMMessage>,
    error: Option<CoreSdkError>,
}

impl PageRead {
    fn older(messages: Vec<IMMessage>, has_older: bool) -> Self {
        Self {
            messages,
            detached: false,
            has_older,
            reached_latest: false,
            head: Vec::new(),
            error: None,
        }
    }

    fn newer(messages: Vec<IMMessage>) -> Self {
        Self {
            messages,
            detached: false,
            has_older: true,
            reached_latest: false,
            head: Vec::new(),
            error: None,
        }
    }

    fn failed(mut self, error: CoreSdkError) -> Self {
        self.error = Some(error);
        self
    }
}

impl ViewEngine {
    pub(crate) fn for_session(mut self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        self.session_guard.bind(watch);
        self
    }

    pub(crate) fn new(
        timeline: TimelineReads,
        session_sync: Option<Arc<dyn SessionSyncRunner>>,
        bus: EventBus,
        attention: AttentionRegistry,
    ) -> Self {
        let api = Self {
            session_guard: crate::runtime::session_guard::SessionGuard::disabled("view"),
            inner: Arc::new(ViewEngineInner {
                timeline,
                session_sync,
                bus,
                attention,
                foreground_pull: ForegroundPullGuard::default(),
                views: RwLock::new(ViewRegistrations::default()),
                next_id: AtomicU64::new(1),
                refresh_worker: Mutex::new(None),
            }),
        };
        let worker = api.spawn_refresh_worker();
        if let Ok(mut slot) = api.inner.refresh_worker.lock() {
            *slot = Some(worker);
        }
        api
    }

    /// 打开时间线视图。不带 `anchor` 时是最新窗口；带 `anchor` 时围绕目标消息打开
    /// （目标之前、之后各取半页），快照的 `anchorKey` 是目标行的行键。
    pub(crate) async fn open_timeline(
        &self,
        request: OpenTimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.session_guard
            .run(self.open_timeline_inner(request))
            .await
    }

    async fn open_timeline_inner(
        &self,
        request: OpenTimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        let conversation_id = request.conversation_id.trim().to_string();
        let page_size = normalized_message_limit(request.message_limit);
        // Invocation order, not network completion order, decides which same-conversation view wins.
        let (view_id, order) = self.next_view_id("timeline");
        if !conversation_id.is_empty() {
            self.inner.attention.open_timeline(&conversation_id);
        }
        let mut cached_open = false;
        let window = match request.anchor.filter(anchor_is_set) {
            Some(anchor) => {
                self.window_around(&conversation_id, page_size, &anchor)
                    .await?
            }
            None => {
                let local = self.latest_window(&conversation_id, page_size).await?;
                if local.oldest_seq().is_none() && local.has_older {
                    if let Some(mut cached) = self
                        .cached_history_window(&conversation_id, page_size)
                        .await?
                    {
                        cached_open = true;
                        cached.messages.extend(local.messages);
                        cached
                    } else if local.messages.is_empty() {
                        self.complete_latest_window(local, page_size).await?
                    } else {
                        local
                    }
                } else {
                    local
                }
            }
        };
        let repair_first = cached_open
            || (window.attached_to_latest
                && window.anchor_key.is_none()
                && window.oldest_seq().is_none()
                && window.has_older);
        let snapshot = window.snapshot();
        let registered = self.inner.views.write().await.insert_timeline(
            view_id.clone(),
            TimelineViewRegistration {
                page_size,
                order,
                revision: 1,
                window,
                cached_open,
            },
        );
        // Register before starting the foreground pull: its events must have a view to refresh.
        // A known local window still returns without waiting for this background freshness read.
        if registered && !conversation_id.is_empty() {
            self.spawn_foreground_pull(&conversation_id, repair_first);
        }
        Ok(ViewOpenResponse {
            view_id,
            revision: 1,
            snapshot: ViewSnapshot::Timeline(snapshot),
        })
    }

    /// The newest cached segment below an unfilled head. Keep it detached until
    /// the gap is filled so opening offline never advances the read position.
    async fn cached_history_window(
        &self,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<Option<TimelineWindow>> {
        let api = &self.inner.timeline;
        let before = i64::MAX as u64 - 1;
        let (mut messages, more) = api
            .timeline_rows_in_range(conversation_id, 1, before, page_size as usize)
            .await?;
        let Some(last_seq) = messages.first().map(|row| row.conversation_seq) else {
            return Ok(None);
        };
        let (conversation, coverage) = api.timeline_paging_state(conversation_id).await?;
        let start = coverage
            .range_containing(last_seq)
            .map_or(last_seq, |range| range.from);
        let row_count = messages.len();
        let visible_from = conversation.as_ref().map_or(start, |row| {
            start.max(crate::domain::sync_visibility_floor(row).saturating_add(1))
        });
        messages.retain(|row| row.conversation_seq >= visible_from);
        let Some(oldest) = messages.last().map(|message| message.conversation_seq) else {
            return Ok(None);
        };
        let has_older = coverage.has_older(oldest, more || messages.len() < row_count);
        messages.sort_by(IMMessage::compare_for_timeline_asc);
        Ok(Some(TimelineWindow {
            conversation_id: conversation_id.to_string(),
            conversation,
            messages,
            has_older,
            attached_to_latest: false,
            anchor_key: None,
        }))
    }

    /// An empty latest covered range can contain only non-message events while an older visible
    /// message sits below a coverage gap. The sync cursor is already past that gap, so a forward
    /// sync cannot repair this first screen. Read one bounded historical page before declaring the
    /// conversation empty; pending rows alone are not a materialized history window either.
    ///
    /// Existing local history remains local-first. Unknown history uses the same page/fetch budget
    /// and visibility/coverage rules as load-older, without advancing the synchronization cursor.
    async fn open_latest_window(
        &self,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<TimelineWindow> {
        let window = self.latest_window(conversation_id, page_size).await?;
        self.complete_latest_window(window, page_size).await
    }

    async fn complete_latest_window(
        &self,
        window: TimelineWindow,
        page_size: u32,
    ) -> Result<TimelineWindow> {
        if window.oldest_seq().is_some() || !window.has_older {
            return Ok(window);
        }
        let conversation_id = &window.conversation_id;
        let page = match crate::runtime::executor::timeout(
            Duration::from_secs(crate::domain::config::model::defaults::REQUEST_TIMEOUT_SECS),
            self.read_older_page(conversation_id, None, page_size as usize),
        )
        .await
        {
            Ok(page) => page?,
            Err(_) => PageRead::older(Vec::new(), true).failed(CoreSdkError::localized(
                ErrorCode::NetworkTimeout,
                "sdk.view.timeline_timeout",
            )),
        };
        // A proof-only page can unlock rows already on disk. Re-read instead of relying on a
        // message-arrival event, and include a live message/pending send that arrived meanwhile.
        let window = self.latest_window(conversation_id, page_size).await?;
        if window.oldest_seq().is_none() && window.has_older {
            if let Some(error) = page.error {
                return Err(error);
            }
            return Err(CoreSdkError::localized(
                ErrorCode::ServiceUnavailable,
                "sdk.view.timeline_incomplete",
            ));
        }
        Ok(window)
    }

    /// I5：打开会话触发一次该会话定向补拉（fire-and-forget）。best-effort：
    /// 未接线/未连接时静默降级为纯 attention hint（等下一轮收敛）；single-flight 在途去重。
    fn spawn_foreground_pull(&self, conversation_id: &str, repair_first: bool) {
        let Some(session_sync) = self.inner.session_sync.clone() else {
            return;
        };
        if !self.inner.foreground_pull.try_begin(conversation_id) {
            return;
        }
        let conversation_id = conversation_id.to_string();
        let inner = Arc::downgrade(&self.inner);
        let session_guard = self.session_guard.clone();
        spawn_background(async move {
            if repair_first && let Some(inner) = inner.upgrade() {
                // Local outbox rows already paint. Fill the missing history off the open path.
                let api = Self {
                    inner,
                    session_guard: session_guard.clone(),
                };
                api.repair_empty_foreground_windows(&conversation_id).await;
            }
            if let Err(error) = session_sync.request_message_sync(&conversation_id).await {
                tracing::debug!(
                    conversation_id = %conversation_id,
                    error = %error,
                    "前台定向补拉失败（best-effort，等常规收敛补齐）"
                );
            }
            if let Some(inner) = inner.upgrade() {
                // A local write/event may have completed after the initial snapshot was read
                // but before the view was registered. A completed pull (including a no-op)
                // closes that opening race without relying on another message arriving.
                let api = Self {
                    inner: inner.clone(),
                    session_guard,
                };
                if !repair_first {
                    api.repair_empty_foreground_windows(&conversation_id).await;
                }
                api.reread_windows(&ViewRefreshTarget::conversation(&conversation_id))
                    .await;
                inner.foreground_pull.finish(&conversation_id);
            }
        });
    }

    /// The foreground pull can discover history after an initially true-empty local snapshot.
    /// Resolve an empty latest window with the same bounded proof read as initial open; never
    /// replace a located window, a closed/replaced view, or live sent rows received meanwhile.
    async fn repair_empty_foreground_windows(&self, conversation_id: &str) {
        let targets = self
            .timeline_views(|_, view| {
                (view.window.conversation_id == conversation_id
                    && (view.cached_open
                        || (view.window.attached_to_latest
                            && view.window.anchor_key.is_none()
                            && view.window.oldest_seq().is_none())))
                .then_some((view.page_size, view.cached_open))
            })
            .await;
        for (view_id, (page_size, cached_open)) in targets {
            let mut latest = match self.open_latest_window(conversation_id, page_size).await {
                Ok(latest) => latest,
                Err(error) => {
                    warn_refresh(&view_id, &error);
                    continue;
                }
            };
            let update = {
                let mut views = self.inner.views.write().await;
                let Some(view) = views.timelines.get_mut(&view_id) else {
                    continue;
                };
                if cached_open {
                    if !view.cached_open {
                        continue;
                    }
                } else {
                    if !view.window.attached_to_latest
                        || view.window.anchor_key.is_some()
                        || view.window.oldest_seq().is_some()
                    {
                        continue;
                    }
                    merge_live(&mut latest, &view.window.messages);
                }
                commit_timeline(&view_id, view, latest, CompareRows::All)
            };
            self.publish(update);
        }
    }

    /// 最新窗口：比最高已证实 seq 新的行与待发送行照收，其余的行必须落在接着最新的那段区间里。
    async fn latest_window(&self, conversation_id: &str, page_size: u32) -> Result<TimelineWindow> {
        let snapshot = self
            .inner
            .timeline
            .open_timeline(OpenConversationTimelineRequest {
                conversation_id: conversation_id.to_string(),
                message_limit: page_size,
            })
            .await?;
        Ok(TimelineWindow {
            conversation_id: conversation_id.to_string(),
            conversation: snapshot.conversation,
            messages: snapshot.messages,
            has_older: snapshot.has_more,
            attached_to_latest: true,
            anchor_key: None,
        })
    }

    /// 围绕目标消息的窗口。
    ///
    /// - 目标 seq：`messageId` 在本地找得到用本地的 seq，否则用调用方给的 `seq`；两者都没有时
    ///   `sdk.view.anchor_not_found`。目标是待发送行时它就在最新窗口里。
    /// - 本地 `[S - 半页, S + 半页]` 已被区间覆盖：直接读本地，不请求。
    /// - 否则并发发两个请求：以 `before = S + 1` 回填半页（证明 `[m, S]`），以 `after = S` 取
    ///   半页向新的同步页（证明 `[S + 1, M]`，不推进同步游标）。
    /// - 窗口新的一端接上最高已证实 seq 时接在最新，否则 `hasNewer`。
    async fn window_around(
        &self,
        conversation_id: &str,
        page_size: u32,
        anchor: &TimelineAnchor,
    ) -> Result<TimelineWindow> {
        let api = &self.inner.timeline;
        let found = match anchor
            .message_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(message_id) => api
                .find_message(message_id)
                .await?
                .filter(|message| message.conversation_id.trim() == conversation_id),
            None => None,
        };
        let target_seq = match &found {
            Some(message) if message.conversation_seq > 0 => message.conversation_seq,
            Some(pending) => {
                let mut window = self.latest_window(conversation_id, page_size).await?;
                let key = pending.row_key();
                window.anchor_key = window
                    .messages
                    .iter()
                    .any(|message| message.row_key() == key)
                    .then_some(key);
                return Ok(window);
            }
            None => match anchor.seq.filter(|seq| *seq > 0) {
                Some(seq) => seq,
                None => {
                    return Err(CoreSdkError::localized(
                        ErrorCode::MessageNotFound,
                        "sdk.view.anchor_not_found",
                    ));
                }
            },
        };

        let half = (page_size as u64 / 2).max(1);
        let (_, coverage) = api.timeline_paging_state(conversation_id).await?;
        let covered = coverage.range_containing(target_seq).is_some_and(|range| {
            range.from <= target_seq.saturating_sub(half).max(1)
                && (range.to >= target_seq.saturating_add(half)
                    || range.to >= coverage.highest_proven_seq())
        });
        if !covered {
            let Some(sync) = self.inner.session_sync.as_ref() else {
                return Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "未配置同步",
                ));
            };
            let limit = i32::try_from(half).unwrap_or(i32::MAX);
            let (older, newer) = futures::future::join(
                sync.request_message_backfill_before_seq(
                    conversation_id,
                    target_seq.saturating_add(1),
                    limit,
                ),
                sync.request_message_page_after_seq_detached(conversation_id, target_seq, limit),
            )
            .await;
            older?;
            newer?;
        }

        let (conversation, coverage) = api.timeline_paging_state(conversation_id).await?;
        let half = half as usize;
        let (older, rows_below) = match coverage.range_containing(target_seq) {
            Some(range) => {
                api.timeline_rows_in_range(
                    conversation_id,
                    range.from,
                    target_seq.saturating_add(1),
                    half,
                )
                .await?
            }
            // 服务端没有证明目标所在的那一段：只放目标本身，两头都按还有。
            None => {
                let (rows, _) = api
                    .timeline_rows_in_range(
                        conversation_id,
                        target_seq,
                        target_seq.saturating_add(1),
                        1,
                    )
                    .await?;
                (rows, true)
            }
        };
        let highest = coverage.highest_proven_seq();
        let (newer, rows_above, reaches_top) = match coverage.range_containing(target_seq + 1) {
            Some(range) => {
                let (rows, more) = api
                    .timeline_rows_after(conversation_id, target_seq, range.to, half)
                    .await?;
                (rows, more, range.to >= highest)
            }
            None => (Vec::new(), false, target_seq >= highest),
        };
        let attached = !rows_above && reaches_top;
        let mut messages = older;
        messages.reverse();
        messages.extend(newer);
        let mut window = TimelineWindow {
            conversation_id: conversation_id.to_string(),
            conversation,
            messages,
            has_older: true,
            attached_to_latest: false,
            anchor_key: None,
        };
        let oldest = window.oldest_seq().unwrap_or(target_seq.saturating_add(1));
        window.has_older = coverage.has_older(oldest, rows_below);
        if attached {
            let top = window.newest_seq().unwrap_or(target_seq);
            let head = self.head_rows(conversation_id, top).await?;
            append_newer(&mut window, &head);
            window.attached_to_latest = true;
        }
        window.anchor_key = window
            .messages
            .iter()
            .find(|message| match &found {
                Some(target) => message.row_key() == target.row_key(),
                None => message.conversation_seq == target_seq,
            })
            .map(IMMessage::row_key);
        window.trim_older_end(MAX_TIMELINE_WINDOW_MESSAGES);
        Ok(window)
    }

    /// 接上最新时窗口新的一端还要并入的行：`top` 之上的头部未证实行与待发送行。
    async fn head_rows(&self, conversation_id: &str, top: u64) -> Result<Vec<IMMessage>> {
        Ok(self
            .inner
            .timeline
            .reload_timeline_window(
                conversation_id,
                top.saturating_add(1),
                MAX_TIMELINE_WINDOW_MESSAGES,
            )
            .await?
            .messages)
    }

    /// 往旧翻一页。窗口最旧一行为 `O`、页大小 `L`：
    ///
    /// 1. `O-1` 落在某段区间 `[r, ..]` 里：读本地 seq 在 `[r, O-1]` 内、由新到旧的 `L` 行；
    ///    不够 `L` 行而 `r = 1` 就是到了起点；`r > 1` 则以 `before = r` 回填缺的行数，区间扩展后
    ///    在新的区间内接着读。
    /// 2. 区间之外先读取能直接接上窗口的本地连续行，再从第一个缺失位置请求回填。
    /// 3. 断网时返回已经读取的连续行。如果一条也接不上，显示缺口下面独立的一段本地历史；
    ///    将窗口标为脱离最新，让向新翻页仍能补齐缺口。其他回填错误保留已有行，并交给宿主。
    /// 4. 窗口里没有已发送的行：以会话已知最新 seq 之上一位为 `O`。
    ///
    /// 并入的行只经 `view.updated` 推出；返回值只有并入了几行与包含这一页的版本号。
    /// 往旧翻超过窗口上限时从新的一端裁掉，窗口随之脱离最新。
    pub(crate) async fn load_older_timeline(
        &self,
        request: LoadOlderTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.session_guard
            .run(self.load_older_timeline_inner(request))
            .await
    }

    async fn load_older_timeline_inner(
        &self,
        request: LoadOlderTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        let view_id = required_view_id(&request.view_id)?;
        let page_limit = normalized_message_limit(request.message_limit) as usize;
        // view 已关闭（用户切走会话 / silent_refresh 替换了 view）是无害竞态：
        // 加载更多历史对已关闭的 timeline 无意义，静默返回而非报错打断 UI。
        let Some((conversation_id, oldest_seq)) = self
            .with_timeline(&view_id, |view| {
                (
                    view.window.conversation_id.clone(),
                    view.window.oldest_seq(),
                )
            })
            .await
        else {
            return Ok(closed_page(view_id));
        };

        let page = self
            .read_older_page(&conversation_id, oldest_seq, page_limit)
            .await?;

        let (loaded_count, revision, update) = {
            let mut views = self.inner.views.write().await;
            // 网络往返期间 view 被关闭同属无害竞态（拉到的历史丢弃即可，用户已切走）。
            let Some(registration) = views.timelines.get_mut(&view_id) else {
                return Ok(closed_page(view_id));
            };
            // 窗口在往返期间被整体换掉（回到最新、清空记录）：这一页接不到新窗口下面。
            if registration.window.oldest_seq() != oldest_seq {
                (0, registration.revision, None)
            } else {
                let mut next = registration.window.clone();
                if page.detached {
                    next.messages.clear();
                    next.attached_to_latest = false;
                    next.anchor_key = None;
                    registration.cached_open = false;
                }
                let loaded = prepend_older(&mut next, &page.messages);
                next.has_older = page.has_older;
                next.trim_newer_end(MAX_TIMELINE_WINDOW_MESSAGES);
                let update = commit_timeline(&view_id, registration, next, CompareRows::None);
                (loaded, registration.revision, update)
            }
        };
        self.publish(update);
        if let Some(error) = page.error {
            return Err(error);
        }
        Ok(TimelineViewPageResponse {
            view_id,
            loaded_count,
            revision,
        })
    }

    /// 读窗口之下的一页，优先使用本地行。完整规则见 [`Self::load_older_timeline`]。
    async fn read_older_page(
        &self,
        conversation_id: &str,
        oldest_seq: Option<u64>,
        limit: usize,
    ) -> Result<PageRead> {
        let api = &self.inner.timeline;
        let (conversation, mut coverage) = api.timeline_paging_state(conversation_id).await?;
        let visible_from = conversation
            .as_ref()
            .map(crate::domain::sync_visibility_floor)
            .unwrap_or(0)
            .saturating_add(1);
        let window_oldest = match oldest_seq {
            Some(seq) => seq,
            None => conversation
                .as_ref()
                .map(|conversation| conversation.max_seq)
                .unwrap_or(0)
                .max(coverage.highest_proven_seq())
                .saturating_add(1),
        };
        let mut messages: Vec<IMMessage> = Vec::with_capacity(limit);
        let mut backfills = 0;
        loop {
            let lowest = messages
                .last()
                .map(|message| message.conversation_seq)
                .unwrap_or(window_oldest);
            if lowest <= visible_from {
                return Ok(PageRead::older(messages, false));
            }
            let before = match coverage.range_containing(lowest - 1) {
                Some(range) => {
                    let (rows, more) = api
                        .timeline_rows_in_range(
                            conversation_id,
                            range.from.max(visible_from),
                            lowest,
                            limit - messages.len(),
                        )
                        .await?;
                    messages.extend(rows);
                    if messages.len() >= limit || range.from <= visible_from {
                        let oldest = messages
                            .last()
                            .map(|message| message.conversation_seq)
                            .unwrap_or(lowest);
                        return Ok(PageRead::older(messages, coverage.has_older(oldest, more)));
                    }
                    range.from
                }
                None => lowest,
            };
            if backfills == MAX_FETCHES_PER_PAGE {
                return Ok(PageRead::older(messages, true));
            }
            // Older clients can have durable rows without a coverage entry.
            // A materialized adjacent sequence fills that one position for
            // this read. Leave the persisted coverage for server proofs.
            let (cached, more) = if oldest_seq.is_some() {
                api.timeline_rows_in_range(
                    conversation_id,
                    visible_from,
                    before,
                    limit - messages.len(),
                )
                .await?
            } else {
                // First-screen repair needs server coverage before rereading
                // the latest window can discover these durable rows.
                (Vec::new(), false)
            };
            let mut expected = before - 1;
            let adjacent = cached
                .iter()
                .take_while(|row| {
                    if row.conversation_seq != expected {
                        return false;
                    }
                    expected -= 1;
                    true
                })
                .count();
            if adjacent > 0 {
                messages.extend(cached.into_iter().take(adjacent));
                if messages.len() == limit {
                    return Ok(PageRead::older(messages, expected >= visible_from));
                }
                continue;
            }
            backfills += 1;
            if let Err(error) = self
                .backfill_before(conversation_id, before, limit - messages.len())
                .await
            {
                if matches!(
                    error.code(),
                    Some(ErrorCode::NotConnected | ErrorCode::NetworkUnreachable)
                ) {
                    if !messages.is_empty() {
                        return Ok(PageRead::older(messages, true));
                    }
                    if oldest_seq.is_some()
                        && let Some(newest) = cached.first()
                    {
                        let lower = coverage
                            .range_containing(newest.conversation_seq)
                            .map_or(newest.conversation_seq, |range| range.from);
                        let mut lower = lower;
                        let count = cached
                            .iter()
                            .take_while(|row| {
                                if row.conversation_seq < lower.saturating_sub(1) {
                                    return false;
                                }
                                lower = lower.min(row.conversation_seq);
                                true
                            })
                            .count();
                        let hidden = count < cached.len();
                        let mut page = PageRead::older(
                            cached.into_iter().take(count).collect(),
                            coverage.has_older(lower, more || hidden),
                        );
                        page.detached = true;
                        return Ok(page);
                    }
                }
                return Ok(PageRead::older(messages, true).failed(error));
            }
            let (_, extended) = api.timeline_paging_state(conversation_id).await?;
            let progressed = extended.range_containing(before - 1).is_some();
            coverage = extended;
            if !progressed {
                // 服务端没有证明任何东西（不该发生）：不再重复请求，留给下一次往旧翻页。
                return Ok(PageRead::older(messages, true));
            }
        }
    }

    async fn backfill_before(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: usize,
    ) -> Result<()> {
        let Some(sync) = &self.inner.session_sync else {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "未配置同步",
            ));
        };
        sync.request_message_backfill_before_seq(conversation_id, before_seq, limit.max(1) as i32)
            .await
            .map(|_| ())
    }

    /// 往新翻一页，与 [`Self::load_older_timeline`] 对称：在覆盖 `N+1` 的区间内读本地更新的行，
    /// 碰到区间边界就取一页向新的同步页（不推进同步游标）；窗口新的一端接上最高已证实 seq 时
    /// 接在最新，此后实时消息追加进来。取页失败时先并入已经读到的连续行，再返回错误。
    /// 已经接在最新时什么也不做。往新翻超过窗口上限时从旧的一端裁掉。
    pub(crate) async fn load_newer_timeline(
        &self,
        request: LoadNewerTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.session_guard
            .run(self.load_newer_timeline_inner(request))
            .await
    }

    async fn load_newer_timeline_inner(
        &self,
        request: LoadNewerTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        let view_id = required_view_id(&request.view_id)?;
        let page_limit = normalized_message_limit(request.message_limit) as usize;
        let Some((conversation_id, newest_seq, attached, revision, page_size)) = self
            .with_timeline(&view_id, |view| {
                (
                    view.window.conversation_id.clone(),
                    view.window.newest_seq(),
                    view.window.attached_to_latest,
                    view.revision,
                    view.page_size,
                )
            })
            .await
        else {
            return Ok(closed_page(view_id));
        };
        if attached {
            return Ok(TimelineViewPageResponse {
                view_id,
                loaded_count: 0,
                revision,
            });
        }
        let Some(newest_seq) = newest_seq else {
            // 脱离最新却没有已发送的行（不该出现）：直接回到最新。
            return self
                .jump_to_latest_inner(view_id, &conversation_id, page_size)
                .await;
        };

        let page = self
            .read_newer_page(&conversation_id, newest_seq, page_limit)
            .await?;

        let (loaded_count, revision, update) = {
            let mut views = self.inner.views.write().await;
            let Some(registration) = views.timelines.get_mut(&view_id) else {
                return Ok(closed_page(view_id));
            };
            if registration.window.attached_to_latest
                || registration.window.newest_seq() != Some(newest_seq)
            {
                (0, registration.revision, None)
            } else {
                let mut next = registration.window.clone();
                let mut loaded = append_newer(&mut next, &page.messages);
                if page.reached_latest {
                    loaded += append_newer(&mut next, &page.head);
                    next.attached_to_latest = true;
                }
                next.trim_older_end(MAX_TIMELINE_WINDOW_MESSAGES);
                let update = commit_timeline(&view_id, registration, next, CompareRows::None);
                (loaded, registration.revision, update)
            }
        };
        self.publish(update);
        if let Some(error) = page.error {
            return Err(error);
        }
        Ok(TimelineViewPageResponse {
            view_id,
            loaded_count,
            revision,
        })
    }

    /// 读窗口之上的一页（规则见 [`Self::load_newer_timeline`]）。
    async fn read_newer_page(
        &self,
        conversation_id: &str,
        newest_seq: u64,
        limit: usize,
    ) -> Result<PageRead> {
        let api = &self.inner.timeline;
        let (_, mut coverage) = api.timeline_paging_state(conversation_id).await?;
        let mut messages: Vec<IMMessage> = Vec::with_capacity(limit);
        let mut fetches = 0;
        loop {
            let top = messages
                .last()
                .map(|message| message.conversation_seq)
                .unwrap_or(newest_seq);
            let highest = coverage.highest_proven_seq();
            let after = match coverage.range_containing(top.saturating_add(1)) {
                Some(range) => {
                    let (rows, more) = api
                        .timeline_rows_after(conversation_id, top, range.to, limit - messages.len())
                        .await?;
                    messages.extend(rows);
                    if !more && range.to >= highest {
                        return self.reach_latest(conversation_id, messages).await;
                    }
                    if messages.len() >= limit {
                        return Ok(PageRead::newer(messages));
                    }
                    range.to
                }
                // 已在最高已证实 seq 处：之上只有头部未证实行。
                None if top >= highest => {
                    return self.reach_latest(conversation_id, messages).await;
                }
                None => top,
            };
            if fetches == MAX_FETCHES_PER_PAGE {
                return Ok(PageRead::newer(messages));
            }
            fetches += 1;
            if let Err(error) = self
                .fetch_after(conversation_id, after, limit - messages.len())
                .await
            {
                return Ok(PageRead::newer(messages).failed(error));
            }
            let (_, extended) = api.timeline_paging_state(conversation_id).await?;
            let progressed = extended.range_containing(after.saturating_add(1)).is_some();
            coverage = extended;
            if !progressed {
                return Ok(PageRead::newer(messages));
            }
        }
    }

    async fn reach_latest(
        &self,
        conversation_id: &str,
        messages: Vec<IMMessage>,
    ) -> Result<PageRead> {
        let top = messages
            .iter()
            .map(|message| message.conversation_seq)
            .max()
            .unwrap_or(0);
        let mut page = PageRead::newer(messages);
        page.head = self.head_rows(conversation_id, top).await?;
        page.reached_latest = true;
        Ok(page)
    }

    async fn fetch_after(&self, conversation_id: &str, after_seq: u64, limit: usize) -> Result<()> {
        let Some(sync) = &self.inner.session_sync else {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "未配置同步",
            ));
        };
        sync.request_message_page_after_seq_detached(
            conversation_id,
            after_seq,
            limit.max(1) as i32,
        )
        .await
        .map(|_| ())
    }

    /// 窗口直接换成最新窗口（与不带锚点的打开相同），版本号递增并以快照推出。
    pub(crate) async fn jump_to_latest_timeline(
        &self,
        request: TimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.session_guard
            .run(self.jump_to_latest_timeline_inner(request))
            .await
    }

    async fn jump_to_latest_timeline_inner(
        &self,
        request: TimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        let view_id = required_view_id(&request.view_id)?;
        let Some((conversation_id, page_size)) = self
            .with_timeline(&view_id, |view| {
                (view.window.conversation_id.clone(), view.page_size)
            })
            .await
        else {
            return Ok(closed_page(view_id));
        };
        self.jump_to_latest_inner(view_id, &conversation_id, page_size)
            .await
    }

    async fn jump_to_latest_inner(
        &self,
        view_id: String,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<TimelineViewPageResponse> {
        let latest = self.open_latest_window(conversation_id, page_size).await?;
        let loaded_count = latest.messages.len() as u32;
        let (revision, update) = {
            let mut views = self.inner.views.write().await;
            let Some(registration) = views.timelines.get_mut(&view_id) else {
                return Ok(closed_page(view_id));
            };
            let update = replace_timeline(&view_id, registration, latest);
            (registration.revision, Some(update))
        };
        self.publish(update);
        Ok(TimelineViewPageResponse {
            view_id,
            loaded_count,
            revision,
        })
    }

    /// 视图当前的快照与版本号（宿主发现版本号不连续时整体替换用）。
    pub(crate) async fn timeline_snapshot(
        &self,
        request: TimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.session_guard
            .run(self.timeline_snapshot_inner(request))
            .await
    }

    async fn timeline_snapshot_inner(
        &self,
        request: TimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        let view_id = required_view_id(&request.view_id)?;
        self.with_timeline(&view_id, |view| ViewOpenResponse {
            view_id: view_id.clone(),
            revision: view.revision,
            snapshot: ViewSnapshot::Timeline(view.window.snapshot()),
        })
        .await
        .ok_or_else(|| CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.view.not_open"))
    }

    pub(crate) async fn open_conversation_list(
        &self,
        request: OpenConversationListViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.session_guard
            .run(self.open_conversation_list_inner(request))
            .await
    }

    async fn open_conversation_list_inner(
        &self,
        request: OpenConversationListViewRequest,
    ) -> Result<ViewOpenResponse> {
        let request = OpenConversationListViewRequest {
            conversation_limit: normalized_conversation_limit(request.conversation_limit),
        };
        let snapshot = self.conversation_list_snapshot(&request).await?;
        let (view_id, order) = self.next_view_id("conversation_list");
        self.inner.views.write().await.insert_conversation_list(
            view_id.clone(),
            ConversationListViewRegistration {
                request,
                order,
                revision: 1,
                last_snapshot: snapshot.clone(),
            },
        );
        Ok(ViewOpenResponse {
            view_id,
            revision: 1,
            snapshot: ViewSnapshot::ConversationList(snapshot),
        })
    }

    pub(crate) async fn close(&self, request: CloseViewRequest) -> Result<CloseViewResponse> {
        self.session_guard.run(self.close_inner(request)).await
    }

    async fn close_inner(&self, request: CloseViewRequest) -> Result<CloseViewResponse> {
        let view_id = request.view_id.trim();
        if view_id.is_empty() {
            return Ok(CloseViewResponse { closed: false });
        }
        let (closed_timeline, closed_list) = {
            let mut views = self.inner.views.write().await;
            (
                views.timelines.remove(view_id),
                views.conversation_lists.remove(view_id).is_some(),
            )
        };
        // 关时间线即清注意力前台——否则已关会话永远保持 P0，持续错误抢占收敛优先级。
        if let Some(registration) = &closed_timeline {
            self.inner
                .attention
                .close_timeline(&registration.window.conversation_id);
        }
        Ok(CloseViewResponse {
            closed: closed_timeline.is_some() || closed_list,
        })
    }

    async fn with_timeline<T>(
        &self,
        view_id: &str,
        read: impl FnOnce(&TimelineViewRegistration) -> T,
    ) -> Option<T> {
        self.inner
            .views
            .read()
            .await
            .timelines
            .get(view_id)
            .map(read)
    }

    fn publish(&self, update: Option<ViewUpdate>) {
        if let Some(update) = update {
            self.inner.bus.publish(SdkEvent::View(update));
        }
    }

    async fn conversation_list_snapshot(
        &self,
        request: &OpenConversationListViewRequest,
    ) -> Result<crate::domain::HomeTimelineSnapshot> {
        self.inner
            .timeline
            .bootstrap_home(BootstrapHomeTimelineRequest {
                conversation_limit: request.conversation_limit,
            })
            .await
    }

    fn next_view_id(&self, prefix: &str) -> (String, u64) {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        (format!("{prefix}:{id}"), id)
    }
}

fn anchor_is_set(anchor: &TimelineAnchor) -> bool {
    anchor
        .message_id
        .as_deref()
        .is_some_and(|id| !id.trim().is_empty())
        || anchor.seq.is_some_and(|seq| seq > 0)
}

fn required_view_id(view_id: &str) -> Result<String> {
    let view_id = view_id.trim();
    if view_id.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "viewId is required",
        ));
    }
    Ok(view_id.to_string())
}

fn closed_page(view_id: String) -> TimelineViewPageResponse {
    TimelineViewPageResponse {
        view_id,
        loaded_count: 0,
        revision: 0,
    }
}

/// 窗口里要按 id 重读的一行。
struct WindowRow {
    key: String,
    client_msg_id: String,
    server_id: String,
}

impl WindowRow {
    fn of(message: &IMMessage) -> Self {
        Self {
            key: message.row_key(),
            client_msg_id: message.client_msg_id.clone(),
            server_id: message.server_id.clone(),
        }
    }
}

/// 窗口所在会话的可见下限（本地清空记录、服务端历史可见起点）：重读到的行在它之下就移出。
fn visibility_floor(window: &TimelineWindow) -> u64 {
    window
        .conversation
        .as_ref()
        .map(crate::domain::sync_visibility_floor)
        .unwrap_or(0)
}

/// 会话摘要里有取自这次名字变了的人的名字：
///
/// - 标题或末条发送者：身份缓存写入时算受影响会话的同一条规则
///   （[`crate::domain::conversation_shows_person`]），这里直接调用它；
/// - 摘要带着的成员（成员预览、成员列表）里有这个人：成员的 `name` 也在读取时投影。有名字的群
///   不以成员命名，却照样带着成员预览；只按标题与末条发送者推，宿主把增量应用到上一版后，
///   成员的名字仍是旧的，与新快照不一致。
///
/// 第二条只决定打开中的视图重读哪些会话；身份缓存写入时发 `ConversationUpdated` 的范围不变。
fn shows_renamed_people(change: &NameChange, conversation: &Conversation) -> bool {
    change
        .people_in(conversation.conversation_id.trim())
        .any(|user_id| {
            crate::domain::conversation_shows_person(conversation, user_id)
                || conversation
                    .member_preview
                    .iter()
                    .chain(conversation.participants.iter())
                    .any(|member| member.user_id.trim() == user_id)
        })
}

/// 本机刚发出、还没有服务端 seq 的行（发送队列的乐观行，含上传中）。
fn is_local_pending_send(message: &IMMessage) -> bool {
    message.conversation_seq == 0 && message.local_state.is_local
}

fn warn_refresh(view_id: &str, error: &CoreSdkError) {
    tracing::warn!(
        target = "flare_sdk.view",
        view_id,
        error = %error,
        "refresh timeline view failed"
    );
}

/// 换上新窗口；有变化时版本号加 1 并给出对应的更新。
fn commit_timeline(
    view_id: &str,
    registration: &mut TimelineViewRegistration,
    next: TimelineWindow,
    compare: CompareRows<'_>,
) -> Option<ViewUpdate> {
    let change = timeline_change(&registration.window, &next, compare);
    if next.attached_to_latest
        || next.oldest_seq() != registration.window.oldest_seq()
        || next.newest_seq() != registration.window.newest_seq()
    {
        registration.cached_open = false;
    }
    registration.window = next;
    match change {
        TimelineChange::None => None,
        TimelineChange::Delta(delta) => {
            registration.revision += 1;
            Some(ViewUpdate {
                view_id: view_id.to_string(),
                revision: registration.revision,
                kind: ViewUpdateKind::Delta,
                snapshot: None,
                delta: Some(*delta),
            })
        }
        TimelineChange::Snapshot => {
            registration.revision += 1;
            Some(timeline_snapshot_update(view_id, registration))
        }
    }
}

/// 整体换成新窗口（回到最新、清空记录），版本号加 1，以快照推出。
fn replace_timeline(
    view_id: &str,
    registration: &mut TimelineViewRegistration,
    next: TimelineWindow,
) -> ViewUpdate {
    registration.window = next;
    registration.cached_open = false;
    registration.revision += 1;
    timeline_snapshot_update(view_id, registration)
}

fn timeline_snapshot_update(view_id: &str, registration: &TimelineViewRegistration) -> ViewUpdate {
    ViewUpdate {
        view_id: view_id.to_string(),
        revision: registration.revision,
        kind: ViewUpdateKind::Snapshot,
        snapshot: Some(ViewSnapshot::Timeline(registration.window.snapshot())),
        delta: None,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/view/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/view/testing.rs"]
mod harness;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/view/paging_tests.rs"]
mod paging_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/view/open_tests.rs"]
mod open_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/view/window_tests.rs"]
mod window_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/view/name_tests.rs"]
mod name_tests;

pub(crate) mod handle;
