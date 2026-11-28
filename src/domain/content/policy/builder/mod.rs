//! 消息内容构建器 — 与 message_content.proto 对应，构建 MessageContent

mod attachments;
mod cards;
mod notices;
mod rich_document;

use flare_proto::common::{
    AppCardContent, Mention, MentionType, MessageContent, MessageType, TextContent,
};
use serde_json::Value;

const APP_CARD_MINI_PROGRAM: &str = "mini_program";
const APP_CARD_VOTE: &str = "vote";
const APP_CARD_TASK: &str = "task";
const APP_CARD_SCHEDULE: &str = "schedule";
const APP_CARD_ANNOUNCEMENT: &str = "announcement";

fn app_card(
    app_id: impl Into<String>,
    card_type: impl Into<String>,
    title: impl Into<String>,
) -> AppCardContent {
    AppCardContent {
        app_id: app_id.into(),
        card_type: card_type.into(),
        title: title.into(),
        subtitle: String::new(),
        summary: String::new(),
        thumbnail_url: String::new(),
        payload_schema: String::new(),
        payload: Vec::new(),
        actions: Vec::new(),
        attributes: std::collections::HashMap::new(),
    }
}

fn set_json_payload(card: &mut AppCardContent, payload: Value) {
    card.payload_schema = "json".to_string();
    card.payload = serde_json::to_vec(&payload).unwrap_or_default();
}

fn update_json_payload(card: &mut AppCardContent, key: impl Into<String>, value: Value) {
    let mut map = serde_json::from_slice::<Value>(&card.payload)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    map.insert(key.into(), value);
    set_json_payload(card, Value::Object(map));
}

/// 已构建的消息内容（协议层 MessageContent + 类型，便于 encode 与预览）
#[derive(Clone, Debug)]
pub struct BuiltContent {
    pub message_type: MessageType,
    pub inner: MessageContent,
}

impl BuiltContent {
    pub fn new(message_type: MessageType, inner: MessageContent) -> Self {
        Self {
            message_type,
            inner,
        }
    }

    /// 编码为 bytes（写入 Message.content）
    pub fn encode(&self) -> Vec<u8> {
        use prost::Message;
        let mut buf = Vec::with_capacity(self.inner.encoded_len());
        let _ = self.inner.encode(&mut buf);
        buf
    }
}

/// 贴纸消息未指定宽高时，SDK 使用的默认展示边长（正方形占位，与示例客户端一致）。
pub const DEFAULT_STICKER_DISPLAY_SIDE: i32 = 120;

/// 消息内容构建器
#[derive(Clone, Debug, Default)]
pub struct ContentBuilder {
    message_type: MessageType,
    content: Option<MessageContent>,
}

impl ContentBuilder {
    pub fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::Text(
                TextContent {
                    text: text.clone(),
                    mentions: vec![],
                },
            )),
        };
        Self {
            message_type: MessageType::Text,
            content: Some(content),
        }
    }

    pub fn mention_all(mut self, start: i32, length: i32) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Text(ref mut t)) = c.content
        {
            t.mentions.push(Mention {
                r#type: MentionType::All as i32,
                user_id: String::new(),
                user_ids: vec![],
                role_id: String::new(),
                start,
                length,
            });
        }
        self
    }

    pub fn mention_user(mut self, user_id: impl Into<String>, start: i32, length: i32) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Text(ref mut t)) = c.content
        {
            t.mentions.push(Mention {
                r#type: MentionType::User as i32,
                user_id: user_id.into(),
                user_ids: vec![],
                role_id: String::new(),
                start,
                length,
            });
        }
        self
    }

    pub fn build(self) -> BuiltContent {
        let content = self.content.unwrap_or(MessageContent { content: None });
        BuiltContent::new(self.message_type, content)
    }
}
