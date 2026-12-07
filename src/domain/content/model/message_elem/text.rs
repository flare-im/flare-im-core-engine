use super::Elem;
use flare_im_core_protocol_grpc_types::common::{ForwardMode, MentionType, MessageType};

#[derive(Debug, Clone)]
pub struct MentionElem {
    pub r#type: MentionType,
    pub user_id: String,
    pub user_ids: Vec<String>,
    pub role_id: String,
    pub start: i32,
    pub length: i32,
}

#[derive(Debug, Clone)]
pub struct MessagePreviewElem {
    pub message_id: String,
    pub sender_id: String,
    pub r#type: MessageType,
    pub text: String,
    /// 毫秒时间戳
    pub time: u64,
}

#[derive(Debug, Clone)]
pub struct TextElem {
    pub text: String,
    pub mentions: Vec<MentionElem>,
}

#[derive(Debug, Clone)]
pub struct EmojiElem {
    pub emoji: String,
    pub description: String,
    pub extra: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct QuoteElem {
    pub quoted_message_id: String,
    pub quoted_sender_id: String,
    pub quoted_text_preview: String,
    pub quoted_content: Option<Box<Elem>>,
    pub current_content: Option<Box<Elem>>,
}

#[derive(Debug, Clone)]
pub struct ForwardItemElem {
    pub source_message_id: Option<String>,
    pub source_conversation_id: Option<String>,
    pub source_sender_id: Option<String>,
    pub source_sender_name: Option<String>,
    pub source_message_time_ms: Option<u64>,
    pub message_type: MessageType,
    pub plain_text: String,
    pub content: Option<Box<Elem>>,
}

#[derive(Debug, Clone)]
pub struct ForwardElem {
    /// `ForwardMode` 枚举值（与 proto 一致）
    pub mode: ForwardMode,
    pub title: Option<String>,
    pub items: Vec<ForwardItemElem>,
}

#[derive(Debug, Clone)]
pub struct ThreadElem {
    pub thread_id: String,
    pub thread_title: String,
    pub root_content: Option<Box<Elem>>,
    pub metadata: std::collections::HashMap<String, String>,
}

/// 与 `RichTextContent` 一致：Rich Doc JSON 主存储 + 必填 `plain_text`
#[derive(Debug, Clone)]
pub struct RichTextElem {
    pub doc_json: String,
    pub content_schema: String,
    pub plain_text: String,
    pub input_format: Option<String>,
    pub input_format_version: Option<i32>,
    pub source_payload: std::collections::HashMap<String, String>,
    pub title: Option<String>,
    /// SDK 派生检索串（可选；与 proto `search_text` 对齐）
    pub search_text: Option<String>,
    /// SDK 派生渲染提示 JSON 字符串（可选）
    pub render_hints_json: Option<String>,
}
