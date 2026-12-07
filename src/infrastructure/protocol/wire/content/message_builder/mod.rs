//! Assemble the published protobuf message and draft content.

use super::builder::{BuiltContent, ContentBuilder};
use crate::domain::content::model::draft::{DraftEnvelope, DraftOfflinePush};
use crate::domain::conversation::model::ConversationType;
use crate::domain::message::port::MessageIdentity;
use crate::error::{CoreSdkError, ErrorCode, Result};
use flare_im_core_protocol_grpc_types::common::{Message, MessageSource, OfflinePushInfo};

mod dispatch;
mod service;
pub(crate) use dispatch::build_draft;

#[derive(Clone, Debug)]
pub struct MessageBuilderFor<C: MessageIdentity> {
    identity: std::marker::PhantomData<C>,
    envelope: DraftEnvelope,
    content: Option<BuiltContent>,
}

pub struct MessageBuilderServiceFor<C: MessageIdentity>(std::marker::PhantomData<C>);

impl<C: MessageIdentity> MessageBuilderServiceFor<C> {
    pub const INSTANCE: Self = Self(std::marker::PhantomData);
}

impl<C: MessageIdentity> MessageBuilderFor<C> {
    pub fn new(conversation_id: impl Into<String>, sender_id: impl Into<String>) -> Self {
        Self {
            identity: std::marker::PhantomData,
            envelope: DraftEnvelope::new(conversation_id.into(), sender_id.into()),
            content: None,
        }
    }

    /// 设置发送者昵称（展示用）
    pub fn sender_name(mut self, name: impl Into<String>) -> Self {
        self.envelope.sender_name = name.into();
        self
    }

    /// 设置发送者头像 URL（展示用）
    pub fn sender_avatar(mut self, url: impl Into<String>) -> Self {
        self.envelope.sender_avatar = url.into();
        self
    }

    pub fn content(mut self, content: BuiltContent) -> Self {
        self.content = Some(content);
        self
    }

    pub fn single_chat(mut self) -> Self {
        self.envelope.conversation_type = ConversationType::Single;
        self
    }

    pub fn group_chat(mut self) -> Self {
        self.envelope.conversation_type = ConversationType::Group;
        self
    }

    pub fn channel(mut self, channel_id: impl Into<String>) -> Self {
        self.envelope.channel_id = channel_id.into();
        self
    }

    pub fn thread(mut self, thread_id: impl Into<String>) -> Self {
        let thread_id = thread_id.into();
        self.envelope.thread_id = (!thread_id.trim().is_empty()).then_some(thread_id);
        self
    }

    pub fn offline_push(mut self, title: impl Into<String>, body: impl Into<String>) -> Self {
        self.envelope.offline_push_info = Some(DraftOfflinePush {
            title: title.into(),
            body: body.into(),
        });
        self
    }

    pub fn extra(mut self, key: &str, value: impl Into<String>) -> Self {
        self.envelope.extra.insert(key.to_string(), value.into());
        self
    }

    pub fn attributes(self, key: &str, value: impl Into<String>) -> Self {
        self.extra(key, value)
    }

    /// 便捷：构建纯文本消息
    pub fn text(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        text: impl AsRef<str>,
    ) -> Result<Message> {
        let content = ContentBuilder::text(text.as_ref()).build();
        Self::new(conversation_id, sender_id)
            .content(content)
            .build()
    }

    pub fn build(self) -> Result<Message> {
        let content = self.content.ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::InvalidParameter, "message content required")
        })?;
        let mut draft = self.envelope;
        draft.assign_identity::<C>();
        let message_type = content.message_type as i32;
        Ok(Message {
            last_edit_seq: 0,
            reaction_states: Vec::new(),
            server_id: String::new(),
            conversation_id: draft.conversation_id,
            client_msg_id: draft.client_msg_id,
            sender_id: draft.sender_id,
            sender_name: draft.sender_name,
            sender_avatar: draft.sender_avatar,
            source: MessageSource::User as i32,
            conversation_seq: 0,
            created_at: draft.created_at as i64,
            conversation_type: draft.conversation_type.to_proto_int(),
            message_type,
            message_seq: None,
            channel_id: draft.channel_id,
            content: Some(content.inner),
            thread_id: draft.thread_id,
            status: 0,
            retention_policy: None,
            retention_state: None,
            offline_push_info: draft.offline_push_info.map(|push| OfflinePushInfo {
                title: push.title,
                body: push.body,
                ..Default::default()
            }),
            attributes: draft.extra,
            extensions: std::collections::HashMap::new(),
        })
    }
}

pub(crate) const CONTENT_ENCODER: crate::domain::content::port::ContentEncoder =
    crate::domain::content::port::ContentEncoder {
        text: |text| ContentBuilder::text(text).build().encode(),
        rich_doc: |request| Ok(service::rich_doc_content(request)?.encode()),
    };
