//! Published JSON representation of messages and their viewer projection.

use std::borrow::Cow;
use std::collections::HashMap;

use flare_im_core_protocol::common::{
    MessageRetentionPolicy, MessageRetentionState, OfflinePushInfo,
};
use schemars::JsonSchema;
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Deserializer, Serialize};

use super::message::decode_message_enum;
use super::retention::{RetentionView, deserialize_policy, deserialize_state};
use crate::domain::content::model::message_elem::Elem;
use crate::domain::conversation::model::ConversationType;
use crate::domain::media::MediaSource;
use crate::domain::message::model::{
    IMMessage, MessageLocalState, MessageSource, MessageStatus, MessageType, ReactionEntry,
};
use crate::domain::people::policy::display_name::DisplayName;

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ReactionEntry", rename_all = "camelCase")]
#[schemars(rename = "ReactionEntry")]
struct ReactionEntryWire {
    pub emoji: String,
    // 容错读旧服务端的 snake_case key（曾因 server 发 user_ids/客户端要 userIds 导致同步后对端反应丢失）。
    #[serde(default, alias = "user_ids")]
    pub user_ids: Vec<String>,
    pub count: u32,
}

model_wire!(ReactionEntry, ReactionEntryWire);

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageLocalState", rename_all = "camelCase")]
#[schemars(rename = "MessageLocalState")]
struct MessageLocalStateWire {
    /// 是否发送中
    pub sending: bool,
    /// 是否失败
    pub failed: bool,
    /// 本地消息
    pub is_local: bool,
    /// 本地媒体上传中；仅用于 SDK 本地时间线展示，不写入服务端协议语义。
    #[serde(default)]
    pub uploading: bool,
    /// 本地媒体上传进度，范围 0..=100。
    #[serde(default)]
    pub upload_progress: u32,
    /// 本地列表排序时间（毫秒），**不是**服务端会话 `conversation_seq`。
    ///
    /// 用途：待发/未 ACK 消息常保持 `conversation_seq == 0`，可用本字段稳定停留在本地时间线尾部。
    /// 已分配 `conversation_seq` 的服务端消息必须回到 seq 优先排序，避免设备时钟偏移污染权威顺序。
    pub sort_ts: u64,
    /// Local sources `send` still uploads before the message leaves; empty once uploaded.
    #[serde(default)]
    pub pending_uploads: Vec<MediaSource>,
    /// Pictures go up as they were picked (「原图」) instead of compressed.
    #[serde(default)]
    pub send_original: bool,
}

model_wire!(MessageLocalState, MessageLocalStateWire);

/// SDK 层消息类型：与 message.proto 的 Message 属性一致，content 为解码后的 Elem；
/// 另保留 raw_content 与 proto 一致用于持久化/网络，并增加发送者展示字段。
#[derive(Deserialize, JsonSchema)]
#[serde(remote = "IMMessage", rename_all = "camelCase")]
#[schemars(rename = "IMMessage")]
struct IMMessageWire {
    // ==============================
    // Identity
    // ==============================
    /// 服务端唯一ID
    pub server_id: String,

    /// 客户端生成ID（去重）
    pub client_msg_id: String,

    /// 会话ID
    pub conversation_id: String,

    /// 会话类型
    #[serde(deserialize_with = "deserialize_conversation_type")]
    #[schemars(with = "i32")]
    pub conversation_type: ConversationType,

    /// 会话频道 ID：单聊=对方 user_id，群聊=群 ID，频道/话题=对应 ID
    pub channel_id: String,

    /// 发送者
    pub sender_id: String,

    /// 消息来源
    #[serde(deserialize_with = "deserialize_source")]
    #[schemars(with = "i32")]
    pub source: MessageSource,

    // ==============================
    // Sequence / Ordering
    // ==============================
    /// 会话内持久化 replay 序列号。
    pub conversation_seq: u64,

    /// 消息创建时间，Unix epoch millis。
    pub created_at: u64,

    /// 客户端本地创建时间，Unix epoch millis。
    pub client_created_at: u64,

    // ==============================
    // Message Content
    // ==============================
    /// 消息类型
    #[serde(deserialize_with = "deserialize_message_type")]
    #[schemars(with = "i32")]
    pub message_type: MessageType,

    /// proto结构
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<Elem>,

    /// 当前 `MessageContent` 的 protobuf 编码缓存（反序列化时由上层编码生成，不从前端传入）。
    #[serde(skip, default)]
    pub encoded_content: Vec<u8>,

    /// 列表、搜索、绑定层使用的纯文本预览。
    #[serde(default)]
    pub text_preview: String,

    // ==============================
    // Sender Display
    // ==============================
    pub sender_name: String,

    pub sender_avatar: String,

    /// This device's cached copy of `senderAvatar`, written by the core when it reads the
    /// message; absent until the file is cached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_avatar_local_path: Option<String>,

    /// 旧字段：身份缓存里发送者的资料名（是真名字时），否则为空，永不为 id。读发送者名用 `sender`。
    pub sender_display_name: String,

    /// 发送者名：别名、群会话里的会话内昵称、资料名、发送时快照（`sender_name`），都没有时为
    /// 结构化的「无名」。读取时由核心投影，不落库；SDK 交出的消息都带它。
    #[serde(default)]
    pub sender: DisplayName,

    // ==============================
    // Reply / Quote
    // ==============================
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote_preview: Option<String>,

    /// 话题/线程根消息 ID；普通消息为空，话题回复使用该 typed field。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,

    // ==============================
    // Status
    // ==============================
    #[serde(deserialize_with = "deserialize_status")]
    #[schemars(with = "i32")]
    pub status: MessageStatus,

    pub is_read: bool,

    pub is_recalled: bool,

    pub is_edited: bool,

    /// The only client-selectable policy is afterRead. The engine supplies its limits.
    #[serde(default, deserialize_with = "deserialize_policy")]
    #[schemars(with = "Option<String>")]
    pub retention_policy: Option<MessageRetentionPolicy>,

    /// 保留/过期生命周期（服务端权威）。
    #[serde(default, deserialize_with = "deserialize_state")]
    #[schemars(with = "Option<RetentionView>")]
    pub retention_state: Option<MessageRetentionState>,

    // ==============================
    // Mention
    // ==============================
    pub mention_users: Vec<String>,

    pub mention_all: bool,

    // ==============================
    // Push
    // ==============================
    #[serde(skip, default)]
    pub offline_push_info: Option<OfflinePushInfo>,

    // ==============================
    // Extensions
    // ==============================
    pub attributes: HashMap<String, String>,

    /// 扩展数据；未提供时为空。
    #[serde(default)]
    pub extensions: HashMap<String, Vec<u8>>,

    /// 表情反应快照（由 ReactionEvent 驱动更新并持久化）
    #[serde(default)]
    pub reactions: Vec<ReactionEntry>,

    // ==============================
    // Sync / Version
    // ==============================
    pub version: u64,

    pub updated_at: u64,

    // ==============================
    // Local State（SDK 本地状态；绑定层用于展示发送中/失败/本地待 ACK 状态）
    // ==============================
    #[serde(default)]
    pub local_state: MessageLocalState,
}

fn deserialize_enum<'de, D: Deserializer<'de>, T: TryFrom<i32>>(
    deserializer: D,
    field: &str,
) -> Result<T, D::Error> {
    decode_message_enum(field, i32::deserialize(deserializer)?).map_err(serde::de::Error::custom)
}

fn deserialize_conversation_type<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<ConversationType, D::Error> {
    deserialize_enum(deserializer, "conversationType")
}

fn deserialize_source<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<MessageSource, D::Error> {
    deserialize_enum(deserializer, "source")
}

fn deserialize_message_type<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<MessageType, D::Error> {
    deserialize_enum(deserializer, "messageType")
}

fn deserialize_status<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<MessageStatus, D::Error> {
    deserialize_enum(deserializer, "status")
}

impl<'de> Deserialize<'de> for IMMessage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut message = IMMessageWire::deserialize(deserializer)?;
        message.sender_avatar_local_path = None;
        if message.after_read() {
            message.retention_policy = Some(
                crate::domain::message::model::retention::after_read_policy(message.message_type)
                    .map_err(serde::de::Error::custom)?,
            );
        }
        Ok(message)
    }
}

impl JsonSchema for IMMessage {
    fn schema_name() -> Cow<'static, str> {
        IMMessageWire::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        IMMessageWire::schema_id()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        IMMessageWire::json_schema(generator)
    }
}

impl Serialize for IMMessage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if !self.content_restricted() {
            return self.serialize_projection(serializer);
        }
        let mut projected = self.clone();
        crate::domain::enforce_retention_visibility(&mut projected);
        projected.serialize_projection(serializer)
    }
}

impl IMMessage {
    fn serialize_projection<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("IMMessage", 38)?;
        state.serialize_field("serverId", &self.server_id)?;
        state.serialize_field("clientMsgId", &self.client_msg_id)?;
        state.serialize_field("conversationId", &self.conversation_id)?;
        state.serialize_field("conversationType", &self.conversation_type.to_proto_int())?;
        state.serialize_field("channelId", &self.channel_id)?;
        state.serialize_field("senderId", &self.sender_id)?;
        state.serialize_field("source", &i32::from(self.source))?;
        state.serialize_field("conversationSeq", &self.conversation_seq)?;
        state.serialize_field("createdAt", &self.created_at)?;
        state.serialize_field("clientCreatedAt", &self.client_created_at)?;
        state.serialize_field("messageType", &i32::from(self.message_type))?;
        if let Some(content) = &self.content {
            state.serialize_field("content", content)?;
        }
        state.serialize_field("textPreview", &self.text_preview)?;
        state.serialize_field("senderName", &self.sender_name)?;
        state.serialize_field("senderAvatar", &self.sender_avatar)?;
        if let Some(local_path) = &self.sender_avatar_local_path {
            state.serialize_field("senderAvatarLocalPath", local_path)?;
        }
        state.serialize_field("senderDisplayName", &self.sender_display_name)?;
        state.serialize_field("sender", &wire_sender(self))?;
        if let Some(reply_to) = &self.reply_to {
            state.serialize_field("replyTo", reply_to)?;
        }
        if let Some(quote_preview) = &self.quote_preview {
            state.serialize_field("quotePreview", quote_preview)?;
        }
        if let Some(thread_id) = &self.thread_id {
            state.serialize_field("threadId", thread_id)?;
        }
        state.serialize_field("status", &i32::from(self.status))?;
        state.serialize_field("isRead", &self.is_read)?;
        state.serialize_field("isRecalled", &self.is_recalled)?;
        state.serialize_field("isEdited", &self.is_edited)?;
        if self.after_read() {
            state.serialize_field("retentionPolicy", "afterRead")?;
        }
        if let Some(retention) = &self.retention_state {
            state.serialize_field("retentionState", &RetentionView::from(retention))?;
        }
        state.serialize_field("mentionUsers", &self.mention_users)?;
        state.serialize_field("mentionAll", &self.mention_all)?;
        if self
            .attributes
            .contains_key(crate::domain::message::model::receipt::READ_SUMMARY_JSON_KEY)
        {
            let mut attributes = self.attributes.clone();
            attributes.remove(crate::domain::message::model::receipt::READ_SUMMARY_JSON_KEY);
            state.serialize_field("attributes", &attributes)?;
        } else {
            state.serialize_field("attributes", &self.attributes)?;
        }
        state.serialize_field("extensions", &self.extensions)?;
        state.serialize_field(
            "reactions",
            &crate::domain::message::normalized_reactions(&self.reactions),
        )?;
        state.serialize_field("version", &self.version)?;
        state.serialize_field("updatedAt", &self.updated_at)?;
        state.serialize_field("localState", &self.local_state)?;
        state.serialize_field("timelineKey", &self.timeline_key())?;
        state.serialize_field("timelineSortTs", &self.timeline_sort_ts())?;
        state.serialize_field("receipt", &self.receipt_view())?;
        state.end()
    }
}

/// wire 上的 `sender`。字段还是默认值（「无名」且没有 id 尾）而消息有发送者 id 或发送时快照时，
/// 说明它没经过投影，也不是从 proto 构造的（例如宿主发回的 JSON 不带 `sender`），这时给出发送时快照。
/// 投影的结果不会是这个默认值：有发送者 id 时「无名」带 id 尾，有快照时是快照。
fn wire_sender(message: &IMMessage) -> std::borrow::Cow<'_, DisplayName> {
    if message.sender == DisplayName::default() {
        std::borrow::Cow::Owned(message.snapshot_sender())
    } else {
        std::borrow::Cow::Borrowed(&message.sender)
    }
}
