//! The published JSON form of local query filters.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::conversation::model::ConversationType;
use crate::domain::{ConversationListQuery, MessageSearchKind, MessageSearchQuery};

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageSearchKind", rename_all = "camelCase")]
#[schemars(rename = "MessageSearchKind")]
enum MessageSearchKindWire {
    /// 消息记录页签：不额外限制消息类型。
    Message,
    /// 文本类消息：Text / RichText / Quote。
    Text,
    /// 媒体集合：Image / Video / Audio / File / ImageGroup。
    Media,
    Image,
    Video,
    Audio,
    /// 文件附件：支持按 typed 文件名、描述、MIME 与文件 ID 搜索。
    File,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageSearchQuery", rename_all = "camelCase", default)]
#[schemars(rename = "MessageSearchQuery")]
struct MessageSearchQueryWire {
    pub keyword: Option<String>,
    pub conversation_id: Option<String>,
    pub sender_id: Option<String>,
    /// 起始消息时间（毫秒，含）。
    pub from_time: Option<u64>,
    /// 截止消息时间（毫秒，含）。
    pub to_time: Option<u64>,
    pub kinds: Vec<MessageSearchKind>,
    pub limit: u32,
    /// 默认排除已撤回消息。
    pub include_recalled: bool,
}

impl Default for MessageSearchQueryWire {
    fn default() -> Self {
        let MessageSearchQuery {
            keyword,
            conversation_id,
            sender_id,
            from_time,
            to_time,
            kinds,
            limit,
            include_recalled,
        } = MessageSearchQuery::default();
        Self {
            keyword,
            conversation_id,
            sender_id,
            from_time,
            to_time,
            kinds,
            limit,
            include_recalled,
        }
    }
}

#[derive(Default, Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationListQuery", rename_all = "camelCase", default)]
#[schemars(rename = "ConversationListQuery")]
struct ConversationListQueryWire {
    pub keyword: Option<String>,
    pub include_archived: bool,
    pub unread_only: bool,
    pub mention_me_only: bool,
    pub pinned_only: bool,
    pub muted_only: Option<bool>,
    pub has_draft_only: bool,
    /// 标记消息所在会话。core 当前没有“会话标签”模型，因此只支持消息标记聚合。
    pub has_marked_messages: bool,
    pub conversation_types: Vec<ConversationType>,
    /// cursor 为会话 ID，表示从该会话之后开始。
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

model_wire!(MessageSearchKind, MessageSearchKindWire);
model_wire!(MessageSearchQuery, MessageSearchQueryWire);
model_wire!(ConversationListQuery, ConversationListQueryWire);
