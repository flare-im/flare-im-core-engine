//! 消息内容构建器 — 与 message_content.proto 对应，构建 MessageContent

mod attachments;
mod cards;
mod notices;
mod rich_document;

use flare_im_core_protocol_grpc_types::common::{
    Mention, MentionType, MessageContent, MessageType, TextContent,
};

use crate::domain::content::DEFAULT_STICKER_DISPLAY_SIDE;
use crate::domain::content::model::draft::RawDraftContent;
/// 已构建的消息内容（协议层 MessageContent + 类型，便于 encode 与预览）
#[derive(Clone, Debug)]
pub struct BuiltContent {
    pub message_type: MessageType,
    pub inner: MessageContent,
}

/// 消息内容构建器
#[derive(Clone, Debug, Default)]
pub struct ContentBuilder {
    pub(crate) message_type: MessageType,
    pub(crate) content: Option<MessageContent>,
}

impl BuiltContent {
    pub fn new(message_type: MessageType, inner: MessageContent) -> Self {
        Self {
            message_type,
            inner,
        }
    }

    pub(crate) fn into_draft_content(self) -> RawDraftContent {
        RawDraftContent {
            message_type: self.message_type,
            bytes: self.encode(),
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

impl ContentBuilder {
    pub fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Text(
                    TextContent {
                        text: text.clone(),
                        mentions: vec![],
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Text,
            content: Some(content),
        }
    }

    pub fn mention_all(mut self, start: i32, length: i32) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Text(
                ref mut t,
            )) = c.content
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
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Text(
                ref mut t,
            )) = c.content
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
