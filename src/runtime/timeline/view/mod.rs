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
    BootstrapHomeTimelineRequest, CloseViewRequest, CloseViewResponse, ConversationView,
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

use crate::application::queries::timeline::timeline_projection::{
    AnchorPullState, PendingTimelineAnchor, TimelineViewRegistration, commit_timeline,
    replace_timeline,
};
use crate::application::queries::timeline::timeline_window::{
    CompareRows, MAX_TIMELINE_WINDOW_MESSAGES, TimelineChange, TimelineWindow, append_newer,
    apply_reread_rows, json_changed, merge_live, timeline_change, unsent_rows_in_span,
};
use crate::application::queries::timeline::view_refresh::{
    MessageRef, ViewRefreshPlan, ViewRefreshTarget, conversation_list_view_update, keyed_delta_ops,
    view_refresh_plan,
};

mod avatar_prefetch;
mod prefetch;
mod reads;
mod refresh;

pub(crate) use crate::runtime::timeline::view::reads::TimelineReads;

const VIEW_REFRESH_DEBOUNCE: Duration = Duration::from_millis(40);
const MAX_TIMELINE_VIEWS: usize = 8;
const MAX_CONVERSATION_LIST_VIEWS: usize = 2;

/// 一次往旧或往新翻页最多向服务端要几次：正常一次就够（服务端回满一页或到达端点），多的只是兜底。
const MAX_FETCHES_PER_PAGE: usize = 3;

#[derive(Clone)]
pub(crate) struct ViewEngine {
    session_guard: crate::runtime::session::guard::SessionGuard,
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
    /// Downloads the media open windows show; none when the account keeps no media cache.
    prefetch: Option<prefetch::MediaPrefetch>,
    /// Downloads the avatars open conversation lists show; none without a media cache.
    avatars: Option<avatar_prefetch::AvatarPrefetch>,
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
        if let Some(prefetch) = &self.prefetch {
            prefetch.stop_all();
        }
        if let Some(avatars) = &self.avatars {
            avatars.stop_all();
        }
    }
}

#[derive(Default)]
struct ViewRegistrations {
    timelines: HashMap<String, TimelineViewRegistration>,
    conversation_lists: HashMap<String, ConversationListViewRegistration>,
    foreground_order: u64,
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
        let conversation_id = &registration.window.conversation_id;
        if self.timelines.values().any(|view| {
            &view.window.conversation_id == conversation_id && view.order > registration.order
        }) {
            return false;
        }
        self.timelines
            .retain(|_, view| &view.window.conversation_id != conversation_id);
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
            has_older,
            reached_latest: false,
            head: Vec::new(),
            error: None,
        }
    }

    fn newer(messages: Vec<IMMessage>) -> Self {
        Self {
            messages,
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

mod anchor;
mod open;
mod paging;
mod registration;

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
        media: Option<Arc<dyn crate::domain::media::port::MediaServiceAdapter>>,
    ) -> Self {
        let api = Self {
            session_guard: crate::runtime::session::guard::SessionGuard::disabled("view"),
            inner: Arc::new(ViewEngineInner {
                timeline,
                session_sync,
                bus,
                attention,
                foreground_pull: ForegroundPullGuard::default(),
                views: RwLock::new(ViewRegistrations::default()),
                next_id: AtomicU64::new(1),
                refresh_worker: Mutex::new(None),
                avatars: media.clone().map(avatar_prefetch::AvatarPrefetch::new),
                prefetch: media.map(prefetch::MediaPrefetch::new),
            }),
        };
        let worker = api.spawn_refresh_worker();
        if let Ok(mut slot) = api.inner.refresh_worker.lock() {
            *slot = Some(worker);
        }
        api
    }

    fn publish(&self, update: Option<ViewUpdate>) {
        if let Some(update) = update {
            self.prefetch_update(&update);
            self.prefetch_update_avatars(&update);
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
        .map(ConversationView::visibility_floor)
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
fn shows_renamed_people(change: &NameChange, conversation: &ConversationView) -> bool {
    change
        .people_in(conversation.conversation_id.trim())
        .any(|user_id| {
            crate::domain::people::policy::display_name::conversation_route_shows_person(
                conversation.conversation_type,
                &conversation.channel_id,
                conversation.last_sender_id.as_deref(),
                user_id,
            ) || conversation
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

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/testing.rs"]
mod harness;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/paging_tests.rs"]
mod paging_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/open_tests.rs"]
mod open_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/body_links_tests.rs"]
mod body_links_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/window_tests.rs"]
mod window_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/name_tests.rs"]
mod name_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/prefetch_tests.rs"]
mod prefetch_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/avatar_prefetch_tests.rs"]
mod avatar_prefetch_tests;

pub(crate) mod handle;
