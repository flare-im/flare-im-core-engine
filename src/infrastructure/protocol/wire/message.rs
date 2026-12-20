//! Conversion between Core wire messages and the Engine message projection.

use std::collections::HashMap;

use flare_im_core_protocol::common::{Message as ProtoMessage, MessageContent, ReactionAction};
use prost::Message as ProstMessage;

use super::content::{elem_to_message_content, inbound_elem, mentions_from_content};
use crate::domain::content::model::message_elem::{
    Elem, PLUGIN_MESSAGE_CARD_TYPE, elem_plain_summary,
};
use crate::domain::content::policy::preview_storage::is_redundant_content_text_extra;
use crate::domain::conversation::model::ConversationType;
use crate::domain::message::model::{
    IMMessage, MessageLocalState, MessageStatus, MessageType, PLUGIN_CARD_UNBOUND_KEY,
    PLUGIN_SHARED_ENTITY_KEY, PLUGIN_SHARED_STATE_JSON_KEY, PLUGIN_SHARED_STATE_VERSION_KEY,
    PLUGIN_STATE_BASED_ON_KEY, PLUGIN_STATE_JSON_KEY, PLUGIN_STATE_VERSION_KEY,
    parse_reactions_from_attributes,
};
use crate::error::{CoreSdkError, ErrorCode};

pub(super) fn decode_message_enum<T: TryFrom<i32>>(
    field: &str,
    value: i32,
) -> crate::error::Result<T> {
    T::try_from(value).map_err(|_| {
        CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            format!("unknown message {field} value {value}"),
        )
    })
}

fn is_edited_from_attributes(attributes: &HashMap<String, String>) -> bool {
    if attributes.get("messageFsmState").map(|s| s.as_str()) == Some("EDITED") {
        return true;
    }
    if let Some(v) = attributes.get("currentEditVersion")
        && v.trim().parse::<i32>().unwrap_or(0) > 0
    {
        return true;
    }
    false
}

fn strip_local_message_state(attributes: &mut HashMap<String, String>) {
    attributes.remove(PLUGIN_STATE_JSON_KEY);
    attributes.remove(PLUGIN_STATE_VERSION_KEY);
    attributes.remove(PLUGIN_STATE_BASED_ON_KEY);
    attributes.retain(|key, _| {
        !matches!(
            key.as_str(),
            "serverReactions"
                | "lastEditEventSeq"
                | "lastDeleteEventSeq"
                | "lastPinEventSeq"
                | "lastMarkEventSeq"
                | "lastRetentionScheduledEventSeq"
                | "lastRetentionExpiredEventSeq"
                | "lastRetentionPurgedEventSeq"
        ) && !key.starts_with("lastMarkEventSeq:")
            && !key.starts_with("lastReactionEventSeq:")
    });
    // The view-only read summary never crosses the wire either way.
    attributes.remove(crate::domain::message::model::receipt::READ_SUMMARY_JSON_KEY);
}

fn strip_plugin_shared_state(attributes: &mut HashMap<String, String>) {
    attributes.remove(PLUGIN_SHARED_STATE_JSON_KEY);
    attributes.remove(PLUGIN_SHARED_STATE_VERSION_KEY);
    attributes.remove(PLUGIN_SHARED_ENTITY_KEY);
    attributes.remove(PLUGIN_CARD_UNBOUND_KEY);
}

fn quote_fields(content: Option<&Elem>) -> (Option<String>, Option<String>) {
    let mut reply_to: Option<String> = None;
    let mut quote_preview: Option<String> = None;
    if let Some(Elem::Quote(q)) = content {
        if !q.quoted_message_id.is_empty() {
            reply_to = Some(q.quoted_message_id.clone());
        }
        let preview = if !q.quoted_text_preview.is_empty() {
            q.quoted_text_preview.clone()
        } else {
            q.quoted_content
                .as_deref()
                .map(elem_plain_summary)
                .unwrap_or_default()
        };
        if !preview.is_empty() {
            quote_preview = Some(preview);
        }
    }
    (reply_to, quote_preview)
}

fn apply_wire_reaction_states(
    view: &mut IMMessage,
    states: Vec<flare_im_core_protocol::common::MessageReactionState>,
) {
    for state in states {
        if state.event_seq > 0 {
            let key = format!("lastReactionEventSeq:{}:{}", state.user_id, state.emoji);
            if crate::domain::message_attribute_seq(&view.attributes, &key) >= state.event_seq {
                continue;
            }
            view.attributes.insert(key, state.event_seq.to_string());
            view.apply_reaction_change(
                &state.user_id,
                &state.emoji,
                if state.active {
                    ReactionAction::Add
                } else {
                    ReactionAction::Remove
                } as i32,
            );
        }
    }
}

impl TryFrom<ProtoMessage> for IMMessage {
    type Error = CoreSdkError;

    fn try_from(message: ProtoMessage) -> crate::error::Result<Self> {
        let conversation_type: ConversationType =
            decode_message_enum("conversationType", message.conversation_type)?;
        let source = decode_message_enum("source", message.source)?;
        let message_type = decode_message_enum("messageType", message.message_type)?;
        let status = decode_message_enum("status", message.status)?;
        let encoded_content = message
            .content
            .as_ref()
            .map(|content| content.encode_to_vec())
            .unwrap_or_default();
        // 提及在 wire 上走 content 里的 mentions；`mention_all` / `mention_users`
        // 是本地派生字段。发送侧一直写进 content，接收侧却从来没读回来——
        // 于是对端收到的消息 mentionAll 恒为 false（跨端 @ 高亮与「只接收@我」都因此失效）。
        let decoded_mentions = message
            .content
            .as_ref()
            .map(mentions_from_content)
            .unwrap_or_default();
        let content = message
            .content
            .and_then(|content| content.content)
            .map(inbound_elem)
            .transpose()?;
        let text_preview = content
            .as_ref()
            .map(elem_plain_summary)
            .filter(|summary| !summary.is_empty())
            .unwrap_or_else(crate::domain::content::policy::preview_storage::unknown_preview_json);
        let mut attributes = message.attributes;
        strip_local_message_state(&mut attributes);
        if message.last_edit_seq > 0 {
            attributes.insert("lastEditEventSeq".into(), message.last_edit_seq.to_string());
        }
        if content.is_none() && !is_redundant_content_text_extra(&text_preview) {
            attributes
                .entry("contentText".into())
                .or_insert_with(|| text_preview.clone());
        }
        let is_edited = is_edited_from_attributes(&attributes);
        let reactions = parse_reactions_from_attributes(&attributes);
        let is_recalled = status == MessageStatus::Recalled;
        let created_at = message.created_at.max(0) as u64;
        let thread_id = message
            .thread_id
            .filter(|thread_id| !thread_id.trim().is_empty());
        let (reply_to, quote_preview) = quote_fields(content.as_ref());
        let sender = crate::domain::resolve_person_name(
            &message.sender_id,
            &crate::domain::PersonNameCandidates {
                snapshot: &message.sender_name,
                ..Default::default()
            },
            Some(conversation_type),
        );
        let mut view = Self {
            server_id: message.server_id,
            conversation_id: message.conversation_id,
            client_msg_id: message.client_msg_id,
            sender_id: message.sender_id,
            source,
            conversation_seq: message.conversation_seq,
            created_at,
            client_created_at: created_at,
            conversation_type,
            message_type,
            channel_id: message.channel_id,
            sender_name: message.sender_name,
            sender_avatar: message.sender_avatar,
            sender_avatar_local_path: None,
            content,
            encoded_content,
            text_preview,
            reply_to,
            quote_preview,
            thread_id,
            status,
            is_read: false,
            is_recalled,
            is_edited,
            retention_policy: message.retention_policy,
            retention_state: message.retention_state,
            mention_users: decoded_mentions.user_ids,
            mention_all: decoded_mentions.mention_all,
            offline_push_info: message.offline_push_info,
            attributes,
            extensions: message.extensions,
            reactions,
            sender_display_name: String::new(),
            sender,
            version: 0,
            updated_at: 0,
            local_state: MessageLocalState {
                sending: false,
                failed: false,
                is_local: false,
                uploading: false,
                upload_progress: 0,
                sort_ts: created_at,
                pending_uploads: Vec::new(),
                send_original: false,
            },
        };
        apply_wire_reaction_states(&mut view, message.reaction_states);
        Ok(view)
    }
}

impl IMMessage {
    pub(crate) fn encode_retained_content(
        &mut self,
        content: flare_im_core_protocol::common::message_content::Content,
    ) {
        self.encoded_content = MessageContent {
            content: Some(content),
        }
        .encode_to_vec();
    }

    /// 若 `encoded_content` 为空且存在 `content`（Elem），则编码为 `MessageContent` 写入 `encoded_content`。
    ///
    /// 供发送前落库、可靠队列持久化等与 `to_proto` 一致。
    pub fn materialize_encoded_content_from_elem(&mut self) {
        if !self.encoded_content.is_empty() {
            return;
        }
        if let Some(ref elem) = self.content {
            self.text_preview = elem_plain_summary(elem);
            self.encoded_content = elem_to_message_content(elem).encode_to_vec();
        }
    }

    pub(crate) fn restore_app_card_projection(&mut self) -> crate::error::Result<()> {
        if self.message_type == MessageType::AppCard
            && !self.is_recalled
            && self.status != MessageStatus::Recalled
            && !self
                .retention_state
                .as_ref()
                .is_some_and(crate::domain::retention_hides_content)
            && let Some(
                content @ flare_im_core_protocol::common::message_content::Content::AppCard(_),
            ) = super::content::decode_wire_content(&self.encoded_content)?
        {
            self.content = Some(inbound_elem(content)?);
        }
        Ok(())
    }

    /// 转为 proto Message（用于持久化/网络发送）。
    pub fn to_proto(&self) -> ProtoMessage {
        let content = self
            .encoded_content
            .is_empty()
            .then(|| self.content.as_ref().map(elem_to_message_content))
            .flatten()
            .or_else(|| MessageContent::decode(self.encoded_content.as_slice()).ok())
            .or_else(|| self.content.as_ref().map(elem_to_message_content));
        ProtoMessage {
            server_id: self.server_id.clone(),
            conversation_id: self.conversation_id.clone(),
            client_msg_id: self.client_msg_id.clone(),
            sender_id: self.sender_id.clone(),
            source: self.source.into(),
            conversation_seq: self.conversation_seq,
            created_at: self.created_at as i64,
            conversation_type: self.conversation_type.to_proto_int(),
            message_type: self.message_type.into(),
            message_seq: None,
            channel_id: self.channel_id.clone(),
            sender_name: self.sender_name.clone(),
            sender_avatar: self.sender_avatar.clone(),
            thread_id: self.thread_id.clone(),
            content,
            status: self.status.into(),
            last_edit_seq: 0,
            reaction_states: Vec::new(),
            retention_policy: self.retention_policy.clone(),
            retention_state: self.retention_state.clone(),
            offline_push_info: self.offline_push_info.clone(),
            attributes: {
                let mut attributes = self.attributes.clone();
                strip_local_message_state(&mut attributes);
                strip_plugin_shared_state(&mut attributes);
                attributes
            },
            extensions: self.extensions.clone(),
        }
    }

    /// 通用插件消息信封；不是插件消息或信封无效时为 `None`。
    ///
    /// 只认顶层 APP_CARD `flare.plugin.message.v1`（平台代发的卡片）。`content` 里的 Custom 形态是它的
    /// 投影，只在消息还没有编码缓存时代表它（宿主经 JSON 交来、尚未编码的本地消息；编码时还原成
    /// APP_CARD）。有编码缓存时以缓存为准：wire 上同名的 Custom 不是插件卡（入口不拒收它、Core 不给它
    /// 绑定实体），解码时已投影成占位。
    pub fn plugin_message(&self) -> Option<flare_im_plugin_sdk_protocol::ui::PluginMessage> {
        let payload = match self.content.as_ref() {
            Some(Elem::Custom(custom)) if custom.r#type == PLUGIN_MESSAGE_CARD_TYPE => {
                if self.encoded_content.is_empty() {
                    custom.payload.clone()
                } else {
                    Self::wire_plugin_card_payload(&self.encoded_content)?
                }
            }
            // A card always projects to its Custom form; nothing else needs decoding.
            Some(_) => return None,
            None => Self::wire_plugin_card_payload(&self.encoded_content)?,
        };
        crate::domain::content::model::message_elem::plugin_card_envelope(&payload)
    }

    /// 顶层是不是插件卡（APP_CARD `flare.plugin.message.v1`），不论信封是否合法。有编码缓存时以缓存
    /// 为准；没有时看投影出的 Custom 形态（只有插件卡与宿主经 JSON 交来的本地卡片会是它）。
    pub(crate) fn is_top_level_plugin_card(&self) -> bool {
        if !self.encoded_content.is_empty() {
            return Self::wire_plugin_card_payload(&self.encoded_content).is_some();
        }
        matches!(
            self.content.as_ref(),
            Some(Elem::Custom(custom)) if custom.r#type == PLUGIN_MESSAGE_CARD_TYPE
        ) || matches!(
            self.content.as_ref(),
            Some(Elem::AppCard(card)) if card.card_type == PLUGIN_MESSAGE_CARD_TYPE
        )
    }

    /// wire 内容的顶层是不是插件卡（APP_CARD `flare.plugin.message.v1`）。
    pub(crate) fn content_is_plugin_card(content: &MessageContent) -> bool {
        matches!(
            &content.content,
            Some(flare_im_core_protocol::common::message_content::Content::AppCard(card))
                if card.card_type == PLUGIN_MESSAGE_CARD_TYPE
        )
    }

    /// 编码内容是顶层插件卡 APP_CARD 时它的载荷。
    fn wire_plugin_card_payload(encoded: &[u8]) -> Option<Vec<u8>> {
        match MessageContent::decode(encoded).ok()?.content? {
            flare_im_core_protocol::common::message_content::Content::AppCard(card)
                if card.card_type == PLUGIN_MESSAGE_CARD_TYPE =>
            {
                Some(card.payload)
            }
            _ => None,
        }
    }
}
