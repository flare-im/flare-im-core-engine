use crate::domain::{ConversationView, IMMessage};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TimelineSyncState {
    #[default]
    LocalReady,
    Synced,
    Partial,
}

/// Last successfully materialized synchronization checkpoint for this read scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TimelineFreshness {
    /// Local checkpoint version (summary watermark for home, sequence for a conversation).
    pub local_version: Option<u64>,
    /// Time of the last completed synchronization, in Unix milliseconds.
    pub last_synced_at: Option<u64>,
    pub first_sync_complete: bool,
}

/// A local read and the completed synchronization checkpoint for its scope.
#[derive(Debug, Clone)]
pub struct ReadResult<T> {
    pub value: T,
    pub freshness: TimelineFreshness,
}

/// Local-only cursor keys. Keep them distinct from server sync and event cursor keys.
pub(crate) enum TimelineSyncScope<'a> {
    Home,
    Conversation(&'a str),
}

impl TimelineSyncScope<'_> {
    pub(crate) fn checkpoint_key(&self) -> String {
        match self {
            Self::Home => "__timeline_sync__".to_owned(),
            Self::Conversation(id) => format!("__timeline_sync__:{id}"),
        }
    }
}

impl From<crate::domain::SyncCursorVo> for TimelineFreshness {
    fn from(checkpoint: crate::domain::SyncCursorVo) -> Self {
        Self {
            local_version: Some(checkpoint.last_seq),
            last_synced_at: Some(checkpoint.synced_at),
            first_sync_complete: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapHomeTimelineRequest {
    pub conversation_limit: u32,
}

impl Default for BootstrapHomeTimelineRequest {
    fn default() -> Self {
        Self {
            conversation_limit: default_conversation_limit(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenConversationTimelineRequest {
    pub conversation_id: String,
    pub message_limit: u32,
}

impl Default for OpenConversationTimelineRequest {
    fn default() -> Self {
        Self {
            conversation_id: String::new(),
            message_limit: default_message_limit(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HomeTimelineSnapshot {
    pub conversations: Vec<ConversationView>,
    /// Unread total across all conversations, not only the returned ones
    /// (the rule of `conversation.total_unread`).
    pub total_unread: u64,
    pub sync_state: TimelineSyncState,
    pub freshness: TimelineFreshness,
}

#[derive(Debug, Clone)]
pub struct ConversationTimelineSnapshot {
    pub conversation: Option<ConversationView>,
    pub messages: Vec<IMMessage>,
    pub has_more: bool,
    pub freshness: TimelineFreshness,
}

#[derive(Debug, Clone)]
pub struct OpenTimelineViewRequest {
    pub conversation_id: String,
    pub message_limit: u32,
    /// 围绕某条消息打开（搜索结果、引用、置顶跳转）；不带时打开最新窗口。
    pub anchor: Option<TimelineAnchor>,
}

/// 定位目标：`message_id` 是服务端 id 或客户端 id，本地找得到就用本地的 seq；找不到时用
/// 调用方给的 `seq`（搜索结果、引用、置顶都带 seq）。两者都没有时打开失败
/// （`sdk.view.anchor_not_found`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimelineAnchor {
    pub message_id: Option<String>,
    pub seq: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct LoadOlderTimelineViewRequest {
    pub view_id: String,
    pub message_limit: u32,
}

#[derive(Debug, Clone)]
pub struct LoadNewerTimelineViewRequest {
    pub view_id: String,
    pub message_limit: u32,
}

/// 只带视图 id 的时间线请求：`view.timeline.jump_to_latest` 与 `view.timeline.snapshot`。
#[derive(Debug, Clone)]
pub struct TimelineViewRequest {
    pub view_id: String,
}

/// `view.timeline.prefetch_gallery`: a gallery opened on, or paged to, `message_id` of an open
/// timeline view.
#[derive(Debug, Clone)]
pub struct PrefetchGalleryRequest {
    pub view_id: String,
    pub message_id: String,
}

#[derive(Debug, Clone)]
pub struct OpenConversationListViewRequest {
    pub conversation_limit: u32,
}

#[derive(Debug, Clone)]
pub struct CloseViewRequest {
    pub view_id: String,
}

/// 时间线视图的窗口：按时间线顺序排列的一段消息行，以及两个方向还有没有、是否接在最新。
///
/// - `has_older`：窗口最旧一行之下还有可见消息，只由已证实连续区间回答；
/// - `has_newer`：窗口之上还有消息，当且仅当没有接在最新；
/// - `attached_to_latest`：窗口最新一行就是本地最新的已发送行，实时消息会追加进来；
/// - `anchor_key`：围绕某条消息打开时目标行的行键（[`IMMessage::row_key`]），宿主据此滚到并高亮。
#[derive(Debug, Clone)]
pub struct TimelineViewSnapshot {
    pub conversation: Option<ConversationView>,
    pub messages: Vec<IMMessage>,
    pub has_older: bool,
    pub has_newer: bool,
    pub attached_to_latest: bool,
    pub anchor_key: Option<String>,
    /// Synchronization checkpoint at this snapshot. The view revision orders updates separately.
    pub freshness: Option<TimelineFreshness>,
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ViewSnapshot {
    Timeline(TimelineViewSnapshot),
    ConversationList(HomeTimelineSnapshot),
}

/// 打开视图与 `view.timeline.snapshot` 的返回：视图 id、当前版本号与它对应的快照。
#[derive(Debug, Clone)]
pub struct ViewOpenResponse {
    pub view_id: String,
    pub revision: u64,
    pub snapshot: ViewSnapshot,
}

/// 往旧、往新翻页与回到最新的返回。窗口的变化只经 `view.updated` 事件推出；这里只说
/// 「包含这一页的是版本几」与这一页并入了几行。
#[derive(Debug, Clone)]
pub struct TimelineViewPageResponse {
    pub view_id: String,
    pub loaded_count: u32,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewUpdateKind {
    Snapshot,
    Delta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewDeltaKind {
    Insert,
    Update,
    Remove,
    Move,
}

/// 会话列表视图增量里的一步（按下标）。
#[derive(Debug, Clone)]
pub struct ViewDeltaOp {
    pub op: ViewDeltaKind,
    pub key: String,
    pub index: u32,
    pub from_index: Option<u32>,
    pub item: Option<ConversationView>,
}

/// 视图增量。
///
/// 时间线按行键（[`IMMessage::row_key`]）表达，不带下标，可以幂等重放。宿主按顺序应用：
/// 删 `remove` 里的键；原位替换 `upsert`；`prepend` 放到最前、`append` 放到最后；`reorder`
/// 非空时按它给出的全部键重排；最后更新三个状态字段与 `conversation`（只在变化时带）。
#[derive(Debug, Clone)]
// 变体大小差异是 serde DTO 的固有形态：Timeline 变体内嵌完整 ConversationView。
// 加 Box 虽能收敛栈占用，但会改变各端绑定（wasm/ffi）构造与匹配这个公开类型的
// 写法，代价远大于收益 —— 它是按值传递一次的增量载荷，不在热路径反复拷贝。
#[allow(clippy::large_enum_variant)]
pub enum ViewDelta {
    Timeline {
        /// 更旧的行，按时间线顺序。
        prepend: Vec<IMMessage>,
        /// 更新的行，按时间线顺序。
        append: Vec<IMMessage>,
        /// 已在窗口里的行的新内容，原位替换。
        upsert: Vec<IMMessage>,
        /// 移出窗口的行键。
        remove: Vec<String>,
        /// 窗口的全部行键（新顺序）；只在顺序变化无法用前四步表达时给。
        reorder: Option<Vec<String>>,
        has_older: bool,
        has_newer: bool,
        attached_to_latest: bool,
        conversation: Option<ConversationView>,
    },
    ConversationList {
        ops: Vec<ViewDeltaOp>,
        total_unread: u64,
        sync_state: TimelineSyncState,
    },
}

/// `view.updated` 的载荷。`revision` 按视图严格递增；宿主发现它不等于已应用版本加 1 时，
/// 取 `view.timeline.snapshot` 整体替换（比已应用版本旧的直接丢弃）。
#[derive(Debug, Clone)]
pub struct ViewUpdate {
    pub view_id: String,
    pub revision: u64,
    pub kind: ViewUpdateKind,
    pub snapshot: Option<ViewSnapshot>,
    pub delta: Option<ViewDelta>,
}

#[derive(Debug, Clone)]
pub struct CloseViewResponse {
    pub closed: bool,
}

pub(crate) fn default_conversation_limit() -> u32 {
    100
}

pub(crate) fn default_message_limit() -> u32 {
    40
}

pub fn normalized_conversation_limit(limit: u32) -> u32 {
    limit.clamp(1, 500)
}

pub fn normalized_message_limit(limit: u32) -> u32 {
    limit.clamp(1, 100)
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/timeline/model/tests.rs"]
mod tests;
