//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::MessageReadSummary;
use crate::domain::content::model::message_elem::MessagePreviewElem;
use crate::domain::conversation::model::{
    Conversation, ConversationAccountState, ConversationFanoutMode, ConversationLocalState,
    ConversationParticipant, ConversationParticipantView, ConversationType,
    ConversationUnreadState, ConversationView,
};
use crate::domain::conversation::port::{
    MessageReaderState, ReadReceiptMembersPage, ReadReceiptMembersRequest,
};
use crate::domain::people::policy::display_name::DisplayName;
use std::collections::HashMap;

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationFanoutMode", rename_all = "camelCase")]
#[schemars(rename = "ConversationFanoutMode")]
enum ConversationFanoutModeWire {
    FanOutOnWrite,
    FanOutOnRead,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationType", rename_all = "camelCase")]
#[schemars(rename = "ConversationType")]
enum ConversationTypeWire {
    Unspecified,
    Single,
    Group,
    Ai,
    System,
    Customer,
    Temp,
    Channel,
    Broadcast,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationLocalState", rename_all = "camelCase")]
#[schemars(rename = "ConversationLocalState")]
struct ConversationLocalStateWire {
    /// 草稿光标等 UI 状态可放此处
    #[serde(default)]
    pub draft_cursor: Option<u32>,
}

/// SDK 本地会话参与者快照。单聊不依赖该结构；群聊/频道/客服等非单聊用它支撑群通话、成员面板和后续设置页。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationParticipantView", default)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ConversationParticipant")]
struct ConversationParticipantWire {
    pub user_id: String,
    pub roles: Vec<String>,
    pub muted: bool,
    pub pinned: bool,
    pub attributes: HashMap<String, String>,
    pub joined_at: u64,
    pub nickname: String,
    /// 成员在这个会话里显示成什么（成员列表、@ 选择用）：别名、会话内昵称、资料名，
    /// 都没有时为结构化的「无名」。读取时由核心投影，不落库；SDK 交出的成员都带它。
    pub name: DisplayName,
}

impl Default for ConversationParticipantWire {
    fn default() -> Self {
        let ConversationParticipantView {
            user_id,
            roles,
            muted,
            pinned,
            attributes,
            joined_at,
            nickname,
            name,
        } = ConversationParticipantView::default();
        Self {
            user_id,
            roles,
            muted,
            pinned,
            attributes,
            joined_at,
            nickname,
            name,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(remote = "ConversationParticipant", default)]
#[serde(rename_all = "camelCase")]
struct ConversationParticipantRecordWire {
    pub user_id: String,
    pub roles: Vec<String>,
    pub muted: bool,
    pub pinned: bool,
    pub attributes: HashMap<String, String>,
    pub joined_at: u64,
    pub nickname: String,
}

/// SDK 层会话类型：内部统一使用，从 proto ConversationSummary 获取后即转换为此类型。
/// 与 message.rs 的 IMMessage 一致：扁平字段、serde camelCase。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationView", default)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "Conversation")]
struct ConversationWire {
    // ===============================
    // Identity
    // ===============================
    pub conversation_id: String,
    pub conversation_type: ConversationType,
    pub business_type: String,
    /// 会话路由 ID：单聊为对方 user_id；群/频道为业务 channel（与 proto `channel_id` 一致）
    pub channel_id: String,
    pub members_count: u32,

    // ===============================
    // Display
    // ===============================
    /// 业务名（服务端或业务 SDK 给的会话名），可为空，永不为 id；列表标题读 `title`。
    pub display_name: String,
    /// 列表与聊天头显示的会话标题：备注、单聊对端人名、业务名、无名群的成员名拼接，
    /// 都没有时为结构化的「无名」。读取时由核心投影，不落库；SDK 交出的会话都带它。
    pub title: DisplayName,
    pub avatar_url: String,
    /// This device's cached copy of `avatarUrl`, written by the core when it reads the
    /// conversation; absent until the file is cached. The core caches a stable public
    /// `avatarUrl` of this deployment while a conversation list view shows the row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_local_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,

    // ===============================
    // Last Message
    // ===============================
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sender_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message: Option<MessagePreviewElem>,
    /// 旧字段：最后一条消息发送者在身份缓存里的资料名（是真名字时），否则为本地已存的名字或空串，
    /// 永不为 id。列表读 `last_sender`。
    pub last_sender_nickname: String,
    /// 最后一条消息的发送者名（人名解析链，群会话含会话内昵称）；没有最后一条消息时缺省。
    /// 读取时由核心投影，不落库。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sender: Option<DisplayName>,
    /// 最后一条消息发送者头像 URL
    pub last_sender_avatar_url: String,

    // ===============================
    // Unread
    // ===============================
    pub unread_count: u32,
    /// 已读序列号（与 read_seq 同义）
    pub last_read_seq: u64,
    /// 对端（其他成员）最大已读序列号；用于发送方已读双勾在重连/重登后恢复。
    /// 由服务端同步摘要 `ext.peer_read_seq` 下发并持久化。
    pub peer_read_seq: u64,
    pub max_seq: u64,
    /// 当前用户的历史可见边界；seq <= visible_after_seq 的消息不可见，不参与冷启动回灌。
    pub visible_after_seq: u64,

    // ===============================
    // User Settings
    // ===============================
    pub is_pinned: bool,
    pub is_muted: bool,
    /// Notification preference. None means the sync source did not supply it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_mention_only: Option<bool>,
    /// In a large group, whether the current user turned on notifications for every message
    /// (large groups otherwise alert only on mentions). False when never turned on.
    // 读取时由核心从 `ext` 投影，不落库；核心内部读 `notify_all(conversation)`。
    pub notify_all: bool,
    pub is_archived: bool,

    // ===============================
    // Sync / Time
    // ===============================
    pub version: u64,
    pub updated_at: u64,
    pub created_at: u64,
    /// 更新时间戳（毫秒，用于排序/筛选）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at_ts: Option<u64>,

    // ===============================
    // 扩展
    // ===============================
    /// 扩展键值（与 proto ext 对应）
    pub ext: HashMap<String, String>,
    /// 服务端成员读模型版本。完整成员通过独立 participants 同步拉取。
    pub participant_version: u64,
    /// 摘要级成员预览，最多少量成员，不能作为完整成员列表使用。
    pub member_preview: Vec<ConversationParticipantView>,

    // ===============================
    // 草稿 / @ / 徽标 / 群角色
    // ===============================
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    pub mention_count: u32,
    pub mention_me: bool,
    #[schemars(
        description = "列表行的未读状态（[`super::ConversationUnreadState`]）。读取时由核心投影；存下的值不作数。"
    )]
    pub unread_state: ConversationUnreadState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// 已按需同步到本地的完整成员快照；会话摘要同步不会填充该字段。
    pub participants: Vec<ConversationParticipantView>,

    // ===============================
    // Local State（SDK 内部，不序列化到 DB）
    // ===============================
    #[serde(skip)]
    pub local_state: ConversationLocalState,
}

impl Default for ConversationWire {
    fn default() -> Self {
        let ConversationView {
            conversation_id,
            conversation_type,
            business_type,
            channel_id,
            members_count,
            display_name,
            title,
            avatar_url,
            avatar_local_path,
            remark,
            description,
            last_message_id,
            last_sender_id,
            last_message_at,
            last_message_preview,
            last_message,
            last_sender_nickname,
            last_sender,
            last_sender_avatar_url,
            unread_count,
            last_read_seq,
            peer_read_seq,
            max_seq,
            visible_after_seq,
            is_pinned,
            is_muted,
            is_mention_only,
            notify_all,
            is_archived,
            version,
            updated_at,
            created_at,
            updated_at_ts,
            ext,
            participant_version,
            member_preview,
            draft,
            mention_count,
            mention_me,
            unread_state,
            badge,
            role,
            participants,
            local_state,
        } = ConversationView::default();
        Self {
            conversation_id,
            conversation_type,
            business_type,
            channel_id,
            members_count,
            display_name,
            title,
            avatar_url,
            avatar_local_path,
            remark,
            description,
            last_message_id,
            last_sender_id,
            last_message_at,
            last_message_preview,
            last_message,
            last_sender_nickname,
            last_sender,
            last_sender_avatar_url,
            unread_count,
            last_read_seq,
            peer_read_seq,
            max_seq,
            visible_after_seq,
            is_pinned,
            is_muted,
            is_mention_only,
            notify_all,
            is_archived,
            version,
            updated_at,
            created_at,
            updated_at_ts,
            ext,
            participant_version,
            member_preview,
            draft,
            mention_count,
            mention_me,
            unread_state,
            badge,
            role,
            participants,
            local_state,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(remote = "ConversationAccountState", default, rename_all = "camelCase")]
struct ConversationAccountStateWire {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(remote = "Conversation", default)]
#[serde(rename_all = "camelCase")]
struct ConversationRecordWire {
    // ===============================
    // Identity
    // ===============================
    pub conversation_id: String,
    pub conversation_type: ConversationType,
    pub business_type: String,
    /// 会话路由 ID：单聊为对方 user_id；群/频道为业务 channel（与 proto `channel_id` 一致）
    pub channel_id: String,
    pub members_count: u32,

    // ===============================
    // Display
    // ===============================
    /// 业务名（服务端或业务 SDK 给的会话名），可为空，永不为 id；列表标题读 `title`。
    pub display_name: String,
    pub avatar_url: String,
    #[serde(flatten)]
    pub account: ConversationAccountState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,

    // ===============================
    // Last Message
    // ===============================
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sender_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message: Option<MessagePreviewElem>,
    /// 旧字段：最后一条消息发送者在身份缓存里的资料名（是真名字时），否则为本地已存的名字或空串，
    /// 永不为 id。列表读 `last_sender`。
    pub last_sender_nickname: String,
    /// 最后一条消息的发送者名（人名解析链，群会话含会话内昵称）；没有最后一条消息时缺省。
    /// 读取时由核心投影，不落库。
    /// 最后一条消息发送者头像 URL
    pub last_sender_avatar_url: String,

    // ===============================
    // Unread
    // ===============================
    pub unread_count: u32,
    /// 已读序列号（与 read_seq 同义）
    pub last_read_seq: u64,
    /// 对端（其他成员）最大已读序列号；用于发送方已读双勾在重连/重登后恢复。
    /// 由服务端同步摘要 `ext.peer_read_seq` 下发并持久化。
    pub peer_read_seq: u64,
    pub max_seq: u64,
    /// 当前用户的历史可见边界；seq <= visible_after_seq 的消息不可见，不参与冷启动回灌。
    pub visible_after_seq: u64,

    // ===============================
    // User Settings
    // ===============================
    pub is_pinned: bool,
    pub is_muted: bool,
    /// Notification preference. None means the sync source did not supply it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_mention_only: Option<bool>,
    pub is_archived: bool,

    // ===============================
    // Sync / Time
    // ===============================
    pub version: u64,
    pub updated_at: u64,
    pub created_at: u64,
    /// 更新时间戳（毫秒，用于排序/筛选）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at_ts: Option<u64>,

    // ===============================
    // 扩展
    // ===============================
    /// 扩展键值（与 proto ext 对应）
    pub ext: HashMap<String, String>,
    /// 服务端成员读模型版本。完整成员通过独立 participants 同步拉取。
    pub participant_version: u64,
    /// 摘要级成员预览，最多少量成员，不能作为完整成员列表使用。
    pub member_preview: Vec<ConversationParticipant>,

    // ===============================
    // 草稿 / @ / 徽标 / 群角色
    // ===============================
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    pub mention_count: u32,
    pub mention_me: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// 已按需同步到本地的完整成员快照；会话摘要同步不会填充该字段。
    pub participants: Vec<ConversationParticipant>,

    // ===============================
    // Local State（SDK 内部，不序列化到 DB）
    // ===============================
    #[serde(skip)]
    pub local_state: ConversationLocalState,
}

/// 会话行的未读状态：列表行的未读点、@ 标记与「需要处理」都读它，各端不再自己从
/// 未读数、@ 数和 seq 推。读取会话时由核心投影（[`Conversation::unread_state`]），不落库。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationUnreadState", rename_all = "camelCase")]
#[schemars(rename = "ConversationUnreadState")]
struct ConversationUnreadStateWire {
    pub unread_count: u32,
    pub mention_count: u32,
    /// 有人 @ 我：服务端的 `mention_me` 标记，或 @ 计数大于 0。
    pub mention_me: bool,
    pub last_read_seq: u64,
    pub max_seq: u64,
    pub has_unread: bool,
    /// 还有未读且其中有人 @ 我。
    pub needs_attention: bool,
}

/// 名单里的哪一侧。
#[derive(Serialize, Deserialize)]
#[serde(remote = "MessageReaderState", rename_all = "camelCase")]
enum MessageReaderStateWire {
    Read,
    Unread,
}

/// 名单查询（绑定入参）。
#[derive(Deserialize)]
#[serde(
    remote = "ReadReceiptMembersRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct ReadReceiptMembersRequestWire {
    pub conversation_id: String,
    pub server_msg_id: String,
    pub state: MessageReaderState,
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// 名单的一页（绑定出参）：按 user_id 升序，`nextCursor` 在 `hasMore` 时给出。
#[derive(Serialize, Deserialize)]
#[serde(remote = "ReadReceiptMembersPage", rename_all = "camelCase")]
struct ReadReceiptMembersPageWire {
    pub conversation_id: String,
    pub server_msg_id: String,
    /// false：非群聊或超大群，名单不可用（`userIds` 为空）。
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<MessageReadSummary>,
    pub user_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

model_wire!(ConversationFanoutMode, ConversationFanoutModeWire);
model_wire!(ConversationType, ConversationTypeWire);
model_wire!(ConversationLocalState, ConversationLocalStateWire);
model_wire!(ConversationParticipantView, ConversationParticipantWire);
model_json!(ConversationParticipant, ConversationParticipantRecordWire);
model_wire!(ConversationView, ConversationWire);
model_json!(ConversationAccountState, ConversationAccountStateWire);
model_json!(Conversation, ConversationRecordWire);
model_wire!(ConversationUnreadState, ConversationUnreadStateWire);
model_json!(MessageReaderState, MessageReaderStateWire);
impl<'de> Deserialize<'de> for ReadReceiptMembersRequest {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ReadReceiptMembersRequestWire::deserialize(deserializer)
    }
}
model_json!(ReadReceiptMembersPage, ReadReceiptMembersPageWire);
