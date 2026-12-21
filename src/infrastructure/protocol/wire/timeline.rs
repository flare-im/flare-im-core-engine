//! JSON and schema adapters for typed timeline queries and projections.

use schemars::JsonSchema;
use serde::ser::SerializeSeq;
use serde::{Deserialize, Serialize};

use crate::domain::content::model::body_link::{BodyLink, BodyLinkRange, BodyLinkTarget};
use crate::domain::content::policy::message_body_links::message_body_links;
use crate::domain::message::model::MessageStatus;
use crate::domain::timeline::model::*;
use crate::domain::{ConversationView, IMMessage};

#[derive(Serialize, JsonSchema)]
#[serde(remote = "BodyLink", rename_all = "camelCase")]
#[schemars(rename = "BodyLink")]
struct BodyLinkWire {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<BodyLinkRange>,
    raw_url: String,
    target: BodyLinkTarget,
}

impl Serialize for BodyLink {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        BodyLinkWire::serialize(self, serializer)
    }
}

impl JsonSchema for BodyLink {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        BodyLinkWire::schema_name()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        BodyLinkWire::schema_id()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        BodyLinkWire::json_schema(generator)
    }
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct TimelineMessageWire<'a> {
    #[serde(flatten)]
    message: &'a IMMessage,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    body_links: Vec<BodyLink>,
}

fn serialize_body_rows<S: serde::Serializer>(
    messages: &[IMMessage],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut rows = serializer.serialize_seq(Some(messages.len()))?;
    for message in messages {
        let body_links = if message.content_restricted()
            || message.is_recalled
            || matches!(
                message.status,
                MessageStatus::Recalled | MessageStatus::Deleted
            ) {
            Vec::new()
        } else {
            message
                .content
                .as_ref()
                .map(message_body_links)
                .unwrap_or_default()
        };
        rows.serialize_element(&TimelineMessageWire {
            message,
            body_links,
        })?;
    }
    rows.end()
}

#[derive(Default, Serialize, Deserialize, JsonSchema)]
#[serde(remote = "TimelineSyncState", rename_all = "camelCase")]
#[schemars(rename = "TimelineSyncState")]
enum TimelineSyncStateWire {
    #[default]
    LocalReady,
    Synced,
    Partial,
}

/// Last successfully materialized synchronization checkpoint for this read scope.
#[derive(Default, Serialize, Deserialize, JsonSchema)]
#[serde(remote = "TimelineFreshness", default, rename_all = "camelCase")]
#[schemars(rename = "TimelineFreshness")]
struct TimelineFreshnessWire {
    /// Local checkpoint version (summary watermark for home, sequence for a conversation).
    pub local_version: Option<u64>,
    /// Time of the last completed synchronization, in Unix milliseconds.
    pub last_synced_at: Option<u64>,
    /// Whether the local projection has finished an initial synchronization.
    pub first_sync_complete: bool,
}

/// A local read and the completed synchronization checkpoint for its scope.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ReadResult", rename_all = "camelCase")]
#[schemars(rename = "ReadResult")]
struct ReadResultWire<T> {
    pub value: T,
    #[serde(default)]
    pub freshness: TimelineFreshness,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "BootstrapHomeTimelineRequest", rename_all = "camelCase")]
#[schemars(rename = "BootstrapHomeTimelineRequest")]
struct BootstrapHomeTimelineRequestWire {
    #[serde(default = "default_conversation_limit")]
    pub conversation_limit: u32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "OpenConversationTimelineRequest", rename_all = "camelCase")]
#[schemars(rename = "OpenConversationTimelineRequest")]
struct OpenConversationTimelineRequestWire {
    pub conversation_id: String,
    #[serde(default = "default_message_limit")]
    pub message_limit: u32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "HomeTimelineSnapshot", rename_all = "camelCase")]
#[schemars(rename = "HomeTimelineSnapshot")]
struct HomeTimelineSnapshotWire {
    pub conversations: Vec<ConversationView>,
    /// Unread total across all conversations, not only the returned ones
    /// (the rule of `conversation.total_unread`).
    pub total_unread: u64,
    pub sync_state: TimelineSyncState,
    /// Last completed synchronization checkpoint for the home timeline.
    #[serde(default)]
    pub freshness: TimelineFreshness,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationTimelineSnapshot", rename_all = "camelCase")]
#[schemars(rename = "ConversationTimelineSnapshot")]
struct ConversationTimelineSnapshotWire {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationView>,
    pub messages: Vec<IMMessage>,
    pub has_more: bool,
    /// Last completed synchronization checkpoint for the conversation.
    #[serde(default)]
    pub freshness: TimelineFreshness,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "OpenTimelineViewRequest", rename_all = "camelCase")]
#[schemars(rename = "OpenTimelineViewRequest")]
struct OpenTimelineViewRequestWire {
    pub conversation_id: String,
    #[serde(default = "default_message_limit")]
    pub message_limit: u32,
    /// 围绕某条消息打开（搜索结果、引用、置顶跳转）；不带时打开最新窗口。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TimelineAnchor>,
}

/// 定位目标：`message_id` 是服务端 id 或客户端 id，本地找得到就用本地的 seq；找不到时用
/// 调用方给的 `seq`（搜索结果、引用、置顶都带 seq）。两者都没有时打开失败
/// （`sdk.view.anchor_not_found`）。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "TimelineAnchor", rename_all = "camelCase")]
#[schemars(rename = "TimelineAnchor")]
struct TimelineAnchorWire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "LoadOlderTimelineViewRequest", rename_all = "camelCase")]
#[schemars(rename = "LoadOlderTimelineViewRequest")]
struct LoadOlderTimelineViewRequestWire {
    pub view_id: String,
    #[serde(default = "default_message_limit")]
    pub message_limit: u32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "LoadNewerTimelineViewRequest", rename_all = "camelCase")]
#[schemars(rename = "LoadNewerTimelineViewRequest")]
struct LoadNewerTimelineViewRequestWire {
    pub view_id: String,
    #[serde(default = "default_message_limit")]
    pub message_limit: u32,
}

/// 只带视图 id 的时间线请求：`view.timeline.jump_to_latest` 与 `view.timeline.snapshot`。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "TimelineViewRequest", rename_all = "camelCase")]
#[schemars(rename = "TimelineViewRequest")]
struct TimelineViewRequestWire {
    pub view_id: String,
}

/// `view.timeline.prefetch_gallery`.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "PrefetchGalleryRequest", rename_all = "camelCase")]
#[schemars(rename = "PrefetchGalleryRequest")]
struct PrefetchGalleryRequestWire {
    pub view_id: String,
    pub message_id: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "OpenConversationListViewRequest", rename_all = "camelCase")]
#[schemars(rename = "OpenConversationListViewRequest")]
struct OpenConversationListViewRequestWire {
    #[serde(default = "default_conversation_limit")]
    pub conversation_limit: u32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "CloseViewRequest", rename_all = "camelCase")]
#[schemars(rename = "CloseViewRequest")]
struct CloseViewRequestWire {
    pub view_id: String,
}

/// 时间线视图的窗口：按时间线顺序排列的一段消息行，以及两个方向还有没有、是否接在最新。
///
/// - `has_older`：窗口最旧一行之下还有可见消息，只由已证实连续区间回答；
/// - `has_newer`：窗口之上还有消息，当且仅当没有接在最新；
/// - `attached_to_latest`：窗口最新一行就是本地最新的已发送行，实时消息会追加进来；
/// - `anchor_key`：围绕某条消息打开时目标行的行键（[`IMMessage::row_key`]），宿主据此滚到并高亮。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "TimelineViewSnapshot", rename_all = "camelCase")]
#[schemars(rename = "TimelineViewSnapshot")]
struct TimelineViewSnapshotWire {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationView>,
    #[serde(serialize_with = "serialize_body_rows")]
    #[schemars(with = "Vec<TimelineMessageWire<'_>>")]
    pub messages: Vec<IMMessage>,
    pub has_older: bool,
    pub has_newer: bool,
    pub attached_to_latest: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_key: Option<String>,
    /// Synchronization checkpoint at this snapshot. The view revision orders updates separately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness: Option<TimelineFreshness>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "ViewSnapshot",
    tag = "viewType",
    content = "data",
    rename_all = "camelCase"
)]
#[schemars(rename = "ViewSnapshot")]
#[allow(clippy::large_enum_variant)]
enum ViewSnapshotWire {
    Timeline(TimelineViewSnapshot),
    ConversationList(HomeTimelineSnapshot),
}

/// 打开视图与 `view.timeline.snapshot` 的返回：视图 id、当前版本号与它对应的快照。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ViewOpenResponse", rename_all = "camelCase")]
#[schemars(rename = "ViewOpenResponse")]
struct ViewOpenResponseWire {
    pub view_id: String,
    pub revision: u64,
    pub snapshot: ViewSnapshot,
}

/// 往旧、往新翻页与回到最新的返回。窗口的变化只经 `view.updated` 事件推出；这里只说
/// 「包含这一页的是版本几」与这一页并入了几行。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "TimelineViewPageResponse", rename_all = "camelCase")]
#[schemars(rename = "TimelineViewPageResponse")]
struct TimelineViewPageResponseWire {
    pub view_id: String,
    pub loaded_count: u32,
    pub revision: u64,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ViewUpdateKind", rename_all = "camelCase")]
#[schemars(rename = "ViewUpdateKind")]
enum ViewUpdateKindWire {
    Snapshot,
    Delta,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ViewDeltaKind", rename_all = "camelCase")]
#[schemars(rename = "ViewDeltaKind")]
enum ViewDeltaKindWire {
    Insert,
    Update,
    Remove,
    Move,
}

/// 会话列表视图增量里的一步（按下标）。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ViewDeltaOp", rename_all = "camelCase")]
#[schemars(rename = "ViewDeltaOp")]
struct ViewDeltaOpWire {
    pub op: ViewDeltaKind,
    pub key: String,
    pub index: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<ConversationView>,
}

/// 视图增量。
///
/// 时间线按行键（[`IMMessage::row_key`]）表达，不带下标，可以幂等重放。宿主按顺序应用：
/// 删 `remove` 里的键；原位替换 `upsert`；`prepend` 放到最前、`append` 放到最后；`reorder`
/// 非空时按它给出的全部键重排；最后更新三个状态字段与 `conversation`（只在变化时带）。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "ViewDelta",
    tag = "viewType",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[schemars(rename = "ViewDelta")]
#[allow(clippy::large_enum_variant)]
enum ViewDeltaWire {
    Timeline {
        /// 更旧的行，按时间线顺序。
        #[serde(serialize_with = "serialize_body_rows")]
        #[schemars(with = "Vec<TimelineMessageWire<'_>>")]
        prepend: Vec<IMMessage>,
        /// 更新的行，按时间线顺序。
        #[serde(serialize_with = "serialize_body_rows")]
        #[schemars(with = "Vec<TimelineMessageWire<'_>>")]
        append: Vec<IMMessage>,
        /// 已在窗口里的行的新内容，原位替换。
        #[serde(serialize_with = "serialize_body_rows")]
        #[schemars(with = "Vec<TimelineMessageWire<'_>>")]
        upsert: Vec<IMMessage>,
        /// 移出窗口的行键。
        remove: Vec<String>,
        /// 窗口的全部行键（新顺序）；只在顺序变化无法用前四步表达时给。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reorder: Option<Vec<String>>,
        has_older: bool,
        has_newer: bool,
        attached_to_latest: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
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
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ViewUpdate", rename_all = "camelCase")]
#[schemars(rename = "ViewUpdate")]
struct ViewUpdateWire {
    pub view_id: String,
    pub revision: u64,
    pub kind: ViewUpdateKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<ViewSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<ViewDelta>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "CloseViewResponse", rename_all = "camelCase")]
#[schemars(rename = "CloseViewResponse")]
struct CloseViewResponseWire {
    pub closed: bool,
}

model_wire!(TimelineSyncState, TimelineSyncStateWire);
model_wire!(TimelineFreshness, TimelineFreshnessWire);
model_wire!(ReadResult<T>, ReadResultWire<T>);
model_wire!(
    BootstrapHomeTimelineRequest,
    BootstrapHomeTimelineRequestWire
);
model_wire!(
    OpenConversationTimelineRequest,
    OpenConversationTimelineRequestWire
);
model_wire!(HomeTimelineSnapshot, HomeTimelineSnapshotWire);
model_wire!(
    ConversationTimelineSnapshot,
    ConversationTimelineSnapshotWire
);
model_wire!(OpenTimelineViewRequest, OpenTimelineViewRequestWire);
model_wire!(TimelineAnchor, TimelineAnchorWire);
model_wire!(
    LoadOlderTimelineViewRequest,
    LoadOlderTimelineViewRequestWire
);
model_wire!(
    LoadNewerTimelineViewRequest,
    LoadNewerTimelineViewRequestWire
);
model_wire!(TimelineViewRequest, TimelineViewRequestWire);
model_wire!(PrefetchGalleryRequest, PrefetchGalleryRequestWire);
model_wire!(
    OpenConversationListViewRequest,
    OpenConversationListViewRequestWire
);
model_wire!(CloseViewRequest, CloseViewRequestWire);
model_wire!(TimelineViewSnapshot, TimelineViewSnapshotWire);
model_wire!(ViewSnapshot, ViewSnapshotWire);
model_wire!(ViewOpenResponse, ViewOpenResponseWire);
model_wire!(TimelineViewPageResponse, TimelineViewPageResponseWire);
model_wire!(ViewUpdateKind, ViewUpdateKindWire);
model_wire!(ViewDeltaKind, ViewDeltaKindWire);
model_wire!(ViewDeltaOp, ViewDeltaOpWire);
model_wire!(ViewDelta, ViewDeltaWire);
model_wire!(ViewUpdate, ViewUpdateWire);
model_wire!(CloseViewResponse, CloseViewResponseWire);
