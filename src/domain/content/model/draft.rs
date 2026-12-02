use crate::domain::conversation::model::ConversationType;
use crate::domain::message::port::MessageIdentity;

/// 贴纸消息未指定宽高时，SDK 使用的默认展示边长（正方形占位，与示例客户端一致）。
pub const DEFAULT_STICKER_DISPLAY_SIDE: i32 = 120;

#[derive(Clone, Debug)]
pub struct EditRichDocRequest {
    pub message_id: String,
    pub doc_json: String,
    pub content_schema: String,
    pub plain_text: String,
    pub input_format: Option<String>,
    pub input_format_version: Option<i32>,
    pub source_payload: Option<std::collections::HashMap<String, String>>,
    pub title: Option<String>,
    pub search_text: Option<String>,
    pub render_hints_json: Option<String>,
}

impl EditRichDocRequest {
    pub(crate) fn into_parts(self) -> (String, RichDocInput) {
        (
            self.message_id,
            RichDocInput {
                doc_json: self.doc_json,
                content_schema: self.content_schema,
                plain_text: self.plain_text,
                input_format: self.input_format,
                input_format_version: self.input_format_version,
                source_payload: self.source_payload,
                title: self.title,
                search_text: self.search_text,
                render_hints_json: self.render_hints_json,
            },
        )
    }
}

pub(crate) struct RichDocInput {
    pub doc_json: String,
    pub content_schema: String,
    pub plain_text: String,
    pub input_format: Option<String>,
    pub input_format_version: Option<i32>,
    pub source_payload: Option<std::collections::HashMap<String, String>>,
    pub title: Option<String>,
    pub search_text: Option<String>,
    pub render_hints_json: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DraftEnvelope {
    pub conversation_id: String,
    pub sender_id: String,
    pub sender_name: String,
    pub sender_avatar: String,
    pub conversation_type: ConversationType,
    pub channel_id: String,
    pub thread_id: Option<String>,
    pub offline_push_info: Option<DraftOfflinePush>,
    pub extra: std::collections::HashMap<String, String>,
    pub created_at: u64,
    pub client_msg_id: String,
}

impl DraftEnvelope {
    pub(crate) fn new(conversation_id: String, sender_id: String) -> Self {
        Self {
            conversation_id,
            sender_id,
            ..Default::default()
        }
    }

    pub(crate) fn assign_identity<C: MessageIdentity>(&mut self) {
        self.created_at = C::now_ms();
        self.client_msg_id = C::next_client_id();
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DraftOfflinePush {
    pub title: String,
    pub body: String,
}

pub(crate) struct RawDraftContent {
    pub message_type: crate::domain::MessageType,
    pub bytes: Vec<u8>,
}
