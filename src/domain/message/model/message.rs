//! The committed message projection and its local state.

use std::cmp::Ordering;
use std::collections::HashMap;

use flare_im_core_protocol::common::{
    MessageRetentionPolicy, MessageRetentionState, OfflinePushInfo,
};

use crate::domain::content::model::message_elem::{
    Elem, elem_plain_summary, elem_preview_storage_payload,
};
use crate::domain::content::policy::preview_storage::PreviewStoragePayload;
use crate::domain::conversation::model::ConversationType as DomainConversationType;
use crate::domain::media::MediaSource;
use crate::domain::people::policy::display_name::DisplayName;

const REACTIONS_JSON_KEY: &str = "reactionsJson";

/// 插件卡片状态（`MessageStore::apply_plugin_message_state` 写入）：校验后的 `values` 与版本号。
/// 只属于本机消息库，收发两个方向都不经过 wire，避免对端伪造一个极大版本把后续状态全部挡住。
pub(crate) const PLUGIN_STATE_JSON_KEY: &str = "pluginStateJson";
pub(crate) const PLUGIN_STATE_VERSION_KEY: &str = "pluginStateVersion";
/// 本人层计算时依据的共享层版本（`PluginMessageState::based_on_version`）；没有时不写。
pub(crate) const PLUGIN_STATE_BASED_ON_KEY: &str = "pluginStateBasedOnVersion";

/// Core 在历史、同步与实时下发里给「不是实体绑定那条」的插件卡片（伪造或转发的副本）挂上的标记，
/// 值为 `"true"`。呈现时这样的卡片只读（`unavailableReason: unbound_copy`）。与共享层一样来自 wire、
/// 发送时剥离；发送者给自己的卡片预置它只会让自己的卡片变成只读，不能借此解除 Core 的标记。
pub(crate) const PLUGIN_CARD_UNBOUND_KEY: &str = "pluginCardUnbound";

/// 插件实体的共享状态（共享层）：`values` 快照、版本与实体 id。来自 Core（`EVENT_MESSAGE_PLUGIN_STATE`
/// 事件，以及历史与同步时 Core 挂在消息 extra 上的同名键），可信；只按版本前进（见
/// `MessageStore::apply_plugin_shared_state`）。客户端从不写给对端：发送时剥离。
pub(crate) const PLUGIN_SHARED_STATE_JSON_KEY: &str = "pluginSharedStateJson";
pub(crate) const PLUGIN_SHARED_STATE_VERSION_KEY: &str = "pluginSharedStateVersion";
/// 实体 id 由事件写入；历史 extra 不带它时，呈现时取卡片载荷 `entityPath` 处的值。
pub(crate) const PLUGIN_SHARED_ENTITY_KEY: &str = "pluginSharedEntity";

#[derive(Debug, Clone, Default)]
pub struct ReactionEntry {
    pub emoji: String,
    // 容错读旧服务端的 snake_case key（曾因 server 发 user_ids/客户端要 userIds 导致同步后对端反应丢失）。
    pub user_ids: Vec<String>,
    pub count: u32,
}

pub fn parse_reactions_from_attributes(attributes: &HashMap<String, String>) -> Vec<ReactionEntry> {
    let raw = match attributes.get(REACTIONS_JSON_KEY) {
        Some(v) if !v.trim().is_empty() => v,
        _ => return Vec::new(),
    };
    serde_json::from_slice::<Vec<ReactionEntry>>(raw.as_bytes()).unwrap_or_default()
}

pub fn has_reaction_snapshot_in_attributes(attributes: &HashMap<String, String>) -> bool {
    attributes.contains_key(REACTIONS_JSON_KEY)
}

fn write_reactions_to_attributes(
    attributes: &mut HashMap<String, String>,
    reactions: &[ReactionEntry],
) {
    if let Ok(s) = serde_json::to_string(reactions) {
        attributes.insert(REACTIONS_JSON_KEY.to_string(), s);
    }
}

#[derive(Debug, Clone, Default)]
pub struct MessageLocalState {
    /// 是否发送中
    pub sending: bool,
    /// 是否失败
    pub failed: bool,
    /// 本地消息
    pub is_local: bool,
    /// 本地媒体上传中；仅用于 SDK 本地时间线展示，不写入服务端协议语义。
    pub uploading: bool,
    /// 本地媒体上传进度，范围 0..=100。
    pub upload_progress: u32,
    /// 本地列表排序时间（毫秒），**不是**服务端会话 `conversation_seq`。
    ///
    /// 用途：待发/未 ACK 消息常保持 `conversation_seq == 0`，可用本字段稳定停留在本地时间线尾部。
    /// 已分配 `conversation_seq` 的服务端消息必须回到 seq 优先排序，避免设备时钟偏移污染权威顺序。
    pub sort_ts: u64,
    /// Local sources the content still names and `send` uploads before the message leaves: one per
    /// media item built from a local [`MediaSource`], matched to its item by
    /// [`MediaSource::locator`]. Empty once uploaded, and for media that was already on the media
    /// service. Local only; never sent to the server.
    pub pending_uploads: Vec<MediaSource>,
    /// Pictures go up as they were picked (「原图」) instead of compressed. Local only, kept for a
    /// resend.
    pub send_original: bool,
}

/// SDK 层消息类型：与 message.proto 的 Message 属性一致，content 为解码后的 Elem；
/// 另保留 raw_content 与 proto 一致用于持久化/网络，并增加发送者展示字段。
#[derive(Debug, Clone, Default)]
pub struct IMMessage {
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
    pub conversation_type: DomainConversationType,

    /// 会话频道 ID：单聊=对方 user_id，群聊=群 ID，频道/话题=对应 ID
    pub channel_id: String,

    /// 发送者
    pub sender_id: String,

    /// 消息来源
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
    pub message_type: MessageType,

    /// proto结构
    pub content: Option<Elem>,

    /// 当前 `MessageContent` 的 protobuf 编码缓存（反序列化时由上层编码生成，不从前端传入）。
    pub encoded_content: Vec<u8>,

    /// 列表、搜索、绑定层使用的纯文本预览。
    pub text_preview: String,

    // ==============================
    // Sender Display
    // ==============================
    pub sender_name: String,

    pub sender_avatar: String,

    /// This device's cached copy of `sender_avatar`, filled on read from the local media cache;
    /// absent until the file is cached.
    pub sender_avatar_local_path: Option<String>,

    /// 旧字段：身份缓存里发送者的资料名（是真名字时），否则为空，永不为 id。读发送者名用 `sender`。
    pub sender_display_name: String,

    /// 发送者名：别名、群会话里的会话内昵称、资料名、发送时快照（`sender_name`），都没有时为
    /// 结构化的「无名」。读取时由核心投影，不落库；SDK 交出的消息都带它。
    pub sender: DisplayName,

    // ==============================
    // Reply / Quote
    // ==============================
    pub reply_to: Option<String>,

    pub quote_preview: Option<String>,

    /// 话题/线程根消息 ID；普通消息为空，话题回复使用该 typed field。
    pub thread_id: Option<String>,

    // ==============================
    // Status
    // ==============================
    pub status: MessageStatus,

    pub is_read: bool,

    pub is_recalled: bool,

    pub is_edited: bool,

    /// 保留/过期策略（服务端权威）。
    pub retention_policy: Option<MessageRetentionPolicy>,

    /// 保留/过期生命周期（服务端权威）。
    pub retention_state: Option<MessageRetentionState>,

    // ==============================
    // Mention
    // ==============================
    pub mention_users: Vec<String>,

    pub mention_all: bool,

    // ==============================
    // Push
    // ==============================
    pub offline_push_info: Option<OfflinePushInfo>,

    // ==============================
    // Extensions
    // ==============================
    pub attributes: HashMap<String, String>,

    /// 扩展数据；未提供时为空。
    pub extensions: HashMap<String, Vec<u8>>,

    /// 表情反应快照（由 ReactionEvent 驱动更新并持久化）
    pub reactions: Vec<ReactionEntry>,

    // ==============================
    // Sync / Version
    // ==============================
    pub version: u64,

    pub updated_at: u64,

    // ==============================
    // Local State（SDK 本地状态；绑定层用于展示发送中/失败/本地待 ACK 状态）
    // ==============================
    pub local_state: MessageLocalState,
}

/// Reading a message from JSON.
///
/// The SDK's entry points for reading an [`IMMessage`] from JSON: read messages through them
/// rather than with a `serde_json` call of your own. They read through [`crate::json`]: as
/// `serde_json::from_str` and `serde_json::from_value` do, except that a struct is read from an
/// object only, and that in the browser text is read through a value.
///
/// Why they live here: the reader of a message, together with the reader of its [`Elem`]
/// content, is generic code, and every crate that instantiates it compiles a copy of its own.
/// `Elem` contains itself (quotes, forwards, threads), so the browser bundle's optimizer cannot
/// merge such copies; the bindings and the IndexedDB storage each used to ship one (about
/// 130 KB). With the readers compiled here, other crates reuse this copy wherever Rust shares
/// generic code between crates (opt-level 0, 1, `s` and `z`; the browser bundle builds at `z`),
/// including types that only embed a message, such as a stored snapshot of messages.
impl IMMessage {
    /// Reads a message from JSON text.
    pub fn from_json_str(json: &str) -> serde_json::Result<Self> {
        crate::domain::content::policy::json::from_str(json)
    }

    /// Reads a message from a JSON value.
    pub fn from_json_value(value: serde_json::Value) -> serde_json::Result<Self> {
        crate::domain::content::policy::json::from_value(value)
    }
}

impl IMMessage {
    /// 消息自己能说明的发送者名：发送时快照，没有就是结构化的「无名」。
    /// 读取时的投影（别名、会话内昵称、资料名）由视图组装覆盖它。
    pub fn snapshot_sender(&self) -> DisplayName {
        crate::domain::resolve_person_name(
            &self.sender_id,
            &crate::domain::PersonNameCandidates {
                snapshot: &self.sender_name,
                ..Default::default()
            },
            Some(self.conversation_type),
        )
    }

    /// 填充发送者资料（显示名称）；头像使用 proto 的 sender_avatar。
    pub fn with_sender_profile(mut self, display_name: impl Into<String>) -> Self {
        self.sender_display_name = display_name.into();
        self
    }

    /// 按 `ReactionAction`（1=ADD, 2=REMOVE）应用一次表情反应变更，并同步到 `attributes.reactionsJson`。
    pub fn apply_reaction_change(&mut self, user_id: &str, emoji: &str, action: i32) {
        if user_id.is_empty() || emoji.is_empty() {
            return;
        }
        let add_action = ReactionAction::Add as i32;
        let remove_action = ReactionAction::Remove as i32;
        if action != add_action && action != remove_action {
            return;
        }
        let idx = self.reactions.iter().position(|r| r.emoji == emoji);
        let is_remove = action == remove_action;
        match idx {
            Some(i) => {
                let r = &mut self.reactions[i];
                if is_remove {
                    r.user_ids.retain(|u| u != user_id);
                } else if !r.user_ids.iter().any(|u| u == user_id) {
                    r.user_ids.push(user_id.to_string());
                }
                if r.user_ids.is_empty() {
                    self.reactions.remove(i);
                } else {
                    r.user_ids.sort();
                    r.count = r.user_ids.len() as u32;
                }
            }
            None => {
                if !is_remove {
                    self.reactions.push(ReactionEntry {
                        emoji: emoji.to_string(),
                        user_ids: vec![user_id.to_string()],
                        count: 1,
                    });
                }
            }
        }
        self.reactions.sort_by(|a, b| a.emoji.cmp(&b.emoji));
        write_reactions_to_attributes(&mut self.attributes, &self.reactions);
    }

    /// 本机保存的插件卡片状态；缺失、损坏或超出协议边界时为 `None`。
    pub fn plugin_message_state(
        &self,
    ) -> Option<flare_im_plugin_sdk_protocol::ui::PluginMessageState> {
        let based_on_version = match self.attributes.get(PLUGIN_STATE_BASED_ON_KEY) {
            Some(raw) => Some(raw.parse().ok()?),
            None => None,
        };
        let state = flare_im_plugin_sdk_protocol::ui::PluginMessageState {
            version: self
                .attributes
                .get(PLUGIN_STATE_VERSION_KEY)?
                .parse()
                .ok()?,
            based_on_version,
            values: serde_json::from_slice(self.attributes.get(PLUGIN_STATE_JSON_KEY)?.as_bytes())
                .ok()?,
        };
        state.validate().ok()?;
        Some(state)
    }

    /// 这条插件卡片是否是 Core 标记的未绑定副本（[`PLUGIN_CARD_UNBOUND_KEY`]）。
    pub fn plugin_card_unbound(&self) -> bool {
        self.attributes
            .get(PLUGIN_CARD_UNBOUND_KEY)
            .is_some_and(|value| value == "true")
    }

    /// 共享层版本；没有共享状态时为 0。
    pub fn plugin_shared_state_version(&self) -> u64 {
        self.attributes
            .get(PLUGIN_SHARED_STATE_JSON_KEY)
            .and(self.attributes.get(PLUGIN_SHARED_STATE_VERSION_KEY))
            .and_then(|version| version.parse().ok())
            .unwrap_or(0)
    }

    /// 本机保存的共享层；缺失、损坏或超出协议边界时为 `None`。实体 id 没有存下（只来自历史
    /// extra）时用 `payload_entity`，即卡片载荷 `entityPath` 处的值。
    pub fn plugin_shared_state(
        &self,
        payload_entity: Option<&str>,
    ) -> Option<flare_im_plugin_sdk_protocol::state::SharedState> {
        let entity = self
            .attributes
            .get(PLUGIN_SHARED_ENTITY_KEY)
            .map(String::as_str)
            .or(payload_entity)?;
        flare_im_plugin_sdk_protocol::state::SharedState::from_parts(
            entity,
            self.attributes
                .get(PLUGIN_SHARED_STATE_VERSION_KEY)?
                .parse()
                .ok()?,
            self.attributes.get(PLUGIN_SHARED_STATE_JSON_KEY)?,
        )
        .ok()
    }

    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    pub fn sender_id(&self) -> &str {
        &self.sender_id
    }

    pub fn server_id(&self) -> &str {
        &self.server_id
    }

    pub fn client_msg_id(&self) -> &str {
        &self.client_msg_id
    }

    pub fn conversation_seq(&self) -> u64 {
        self.conversation_seq
    }

    pub fn status(&self) -> MessageStatus {
        self.status
    }

    pub(crate) const CLIENT_TIMELINE_KEY_PREFIX: &str = "client:";

    /// UI/平台 SDK 使用的稳定时间线行 key。
    ///
    /// 服务端已持久化消息以 `server_id` 为权威；`client_msg_id` 只用于尚未 ACK 的本地行。
    /// 下行历史中不同 `server_id` 可能带相同 `client_msg_id`，不能因此被视为同一时间线行。
    pub fn timeline_key(&self) -> String {
        if self.conversation_seq == 0
            && self.local_state.is_local
            && !self.client_msg_id.trim().is_empty()
        {
            return format!("{}{}", Self::CLIENT_TIMELINE_KEY_PREFIX, self.client_msg_id);
        }
        if !self.server_id.trim().is_empty() {
            return format!("server:{}", self.server_id);
        }
        if !self.client_msg_id.trim().is_empty() {
            return format!("{}{}", Self::CLIENT_TIMELINE_KEY_PREFIX, self.client_msg_id);
        }
        if self.conversation_seq > 0 {
            return format!("seq:{}:{}", self.conversation_id, self.conversation_seq);
        }
        format!("ts:{}:{}", self.conversation_id, self.timeline_sort_ts())
    }

    /// 时间线增量与消息 JSON 复用同一 canonical timelineKey；ACK 显式替换本地行身份。
    pub fn row_key(&self) -> String {
        self.timeline_key()
    }

    pub(crate) fn matches_local_send(&self, confirmed: &Self) -> bool {
        self.conversation_seq == 0
            && self.local_state.is_local
            && !self.client_msg_id.trim().is_empty()
            && self.client_msg_id == confirmed.client_msg_id
            && self.conversation_id == confirmed.conversation_id
            && self.sender_id == confirmed.sender_id
    }

    /// 时间线/最新窗口排序时间。
    ///
    /// 已分配 `conversation_seq` 后，服务端顺序是权威，排序时间只作为展示和同 seq 兜底，不再让本地 `sort_ts`
    /// 或偏移的客户端时间把历史消息顶到最新窗口。
    /// 不使用 `updated_at`，避免编辑、状态回写等非新消息变更把历史消息重新顶到列表末尾。
    pub fn timeline_sort_ts(&self) -> u64 {
        if self.conversation_seq > 0 {
            if self.created_at > 0 {
                return self.created_at;
            }
            if self.client_created_at > 0 {
                return self.client_created_at;
            }
            return self.local_state.sort_ts;
        }
        self.local_state
            .sort_ts
            .max(self.created_at)
            .max(self.client_created_at)
    }

    /// 展示时间：服务端已分配序列后优先使用服务端时间；本地待 ACK 消息使用本地排序时间。
    ///
    /// 这样客户端时钟异常只会影响 pending 阶段，ACK/sync 收敛后展示时间会回到服务端时间。
    pub fn display_time_ms(&self) -> u64 {
        if self.conversation_seq > 0 && self.created_at > 0 {
            return self.created_at;
        }
        if self.local_state.sort_ts > 0 {
            return self.local_state.sort_ts;
        }
        self.created_at.max(self.client_created_at)
    }

    /// 快照把不可见的位置编码为带跳过原因的行。其序号参与区间证明，内容不进入消息视图。
    pub(crate) fn is_sync_skip(&self) -> bool {
        self.conversation_seq > 0
            && self
                .attributes
                .get("__sync_skip")
                .is_some_and(|reason| !reason.trim().is_empty())
    }

    /// 本地待 ACK 消息在按会话序列展示时应留在尾部，直到服务端分配 `conversation_seq`。
    ///
    /// 失败消息是终态，不再参与“尾随等待 ACK”语义；它应按发送时的 `sort_ts`
    /// 留在原本时间位置，避免后续新消息被插到失败消息上方。
    pub fn is_local_pending_for_timeline(&self) -> bool {
        self.conversation_seq == 0
            && self.local_state.is_local
            && !self.local_state.failed
            && (self.local_state.sending || self.local_state.uploading)
    }

    /// 本机发出、没拿到 seq、也不在发送中的行（发送失败）：按发送时间留在时间线原位，
    /// 只在窗口铺到那个时间时才进窗口。
    pub fn is_local_unsent_for_timeline(&self) -> bool {
        self.conversation_seq == 0
            && self.local_state.is_local
            && !self.is_local_pending_for_timeline()
    }

    /// 消息时间线升序比较：服务端序列为主，本地待 ACK 消息稳定留在尾部。
    pub fn compare_for_timeline_asc(left: &Self, right: &Self) -> Ordering {
        let left_seq = left.conversation_seq;
        let right_seq = right.conversation_seq;

        if left_seq > 0 && right_seq > 0 {
            return left_seq
                .cmp(&right_seq)
                .then_with(|| left.timeline_sort_ts().cmp(&right.timeline_sort_ts()))
                .then_with(|| left.timeline_key().cmp(&right.timeline_key()));
        }

        let left_pending = left.is_local_pending_for_timeline();
        let right_pending = right.is_local_pending_for_timeline();
        if left_pending != right_pending && (left_seq > 0 || right_seq > 0) {
            return if left_pending {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }

        left.timeline_sort_ts()
            .cmp(&right.timeline_sort_ts())
            .then_with(|| left_seq.cmp(&right_seq))
            .then_with(|| left.timeline_key().cmp(&right.timeline_key()))
    }

    /// 最新窗口降序比较：仓储分页先取最近消息，再由上层按时间线需要反转/合并。
    pub fn compare_for_latest_window_desc(left: &Self, right: &Self) -> Ordering {
        Self::compare_for_timeline_asc(right, left)
    }

    /// 供 `messages.text` 与 `conversations.last_message_preview`：JSON 字符串形态的 [`crate::domain::content::policy::preview_storage::PreviewStoragePayload`]（稳定 `k` + 参数 `a`），供应用端 i18n；与 [`elem_plain_summary`] / [`elem_preview_storage_payload`](crate::domain::content::model::message_elem::elem_preview_storage_payload) 一致。
    pub fn text_for_storage(&self) -> Option<String> {
        serde_json::to_string(&self.preview_payload()?).ok()
    }

    pub(crate) fn preview_payload(&self) -> Option<PreviewStoragePayload> {
        if self.content_restricted() {
            return None;
        }
        let mut payload = elem_preview_storage_payload(self.content.as_ref()?);
        if payload.is_empty_for_last_preview() {
            return None;
        }
        payload.keep_localized_from(&self.text_preview);
        Some(payload)
    }

    /// 发送者头像 URL（来自 proto sender_avatar）
    pub fn avatar_url(&self) -> &str {
        &self.sender_avatar
    }
}

// Re-export proto 消息相关类型（供上层使用）
pub use flare_im_core_protocol::common::MessageType;
pub use flare_im_core_protocol::common::{
    AudioInfo, ConversationType, DeleteScope, DeleteType, ImageFormat, ImageInfo, MarkType,
    Message, MessageSource, MessageStatus, ReactionAction, SendAck, VideoInfo,
};

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/model/message/tests.rs"]
mod tests;
