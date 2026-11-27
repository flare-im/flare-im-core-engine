//! Wire ↔ 领域：会话摘要、成员与最后一条消息预览（`flare_proto` 的 ConversationSummary 一族）。
//! 网络与持久化层拿到 proto 后即在这里转成 [`Conversation`]，domain 与 application 只见领域模型。

use flare_proto::common::{
    ConversationParticipant as WireParticipant, ConversationSummary, MessagePreview,
};

use crate::domain::content::message_elem::MessagePreviewElem;
use crate::domain::conversation::model::{Conversation, ConversationParticipant, ConversationType};

fn proto_ms_to_u64(ms: i64) -> u64 {
    if ms > 0 { ms as u64 } else { 0 }
}

fn u64_to_proto_ms(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

/// 从 proto MessagePreview 转为可序列化的 MessagePreviewElem（供会话列表等使用）
fn message_preview_from_proto(p: &MessagePreview) -> MessagePreviewElem {
    MessagePreviewElem {
        message_id: p.message_id.clone(),
        sender_id: p.sender_id.clone(),
        r#type: p.r#type,
        text: p.text.clone(),
        time: proto_ms_to_u64(p.created_at),
    }
}

/// MessagePreviewElem 转为 proto MessagePreview（持久化/回写用）
fn message_preview_to_proto(e: &MessagePreviewElem) -> MessagePreview {
    MessagePreview {
        message_id: e.message_id.clone(),
        sender_id: e.sender_id.clone(),
        r#type: e.r#type,
        text: e.text.clone(),
        created_at: u64_to_proto_ms(e.time),
    }
}

impl From<WireParticipant> for ConversationParticipant {
    fn from(p: WireParticipant) -> Self {
        let nickname = p.attributes.get("nickname").cloned().unwrap_or_default();
        let name = ConversationParticipant::nickname_name(&p.user_id, &nickname);
        Self {
            user_id: p.user_id,
            roles: p.roles,
            muted: p.muted,
            pinned: p.pinned,
            attributes: p.attributes,
            joined_at: proto_ms_to_u64(p.joined_at),
            nickname,
            name,
        }
    }
}

impl From<ConversationParticipant> for WireParticipant {
    fn from(p: ConversationParticipant) -> Self {
        let mut attributes = p.attributes.clone();
        if !p.nickname.is_empty() {
            attributes
                .entry("nickname".to_string())
                .or_insert_with(|| p.nickname.clone());
        }
        Self {
            user_id: p.user_id,
            roles: p.roles,
            muted: p.muted,
            pinned: p.pinned,
            attributes,
            joined_at: u64_to_proto_ms(p.joined_at),
            // 历史下限由服务端持有并在读取时执行，客户端无权设置：
            // 回传 0 意为「本次请求不修改下限」（服务端对该字段只升不降）。
            visible_from_seq: 0,
            // 「只接收@我」同理：由业务侧（群通知设置）投影下来，不由客户端回传。
            mention_only: false,
        }
    }
}

impl From<ConversationSummary> for Conversation {
    fn from(s: ConversationSummary) -> Self {
        let updated_at = proto_ms_to_u64(s.updated_at);
        let created_at = proto_ms_to_u64(s.created_at);
        let last_message = s.last_message.as_ref().map(message_preview_from_proto);
        let business_type = s
            .attributes
            .get("business_type")
            .cloned()
            .unwrap_or_default();
        let peer_read_seq = s
            .attributes
            .get("peer_read_seq")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_default();
        let peer_read_seq = if peer_read_seq <= s.max_conversation_seq {
            peer_read_seq
        } else {
            0
        };
        let member_preview: Vec<ConversationParticipant> =
            s.member_preview.into_iter().map(Into::into).collect();
        let visible_after_seq = s.visible_after_conversation_seq;
        // 以服务端聚合后的 unread_count 为准；若服务端下发了用户历史可见边界，
        // SDK 仍在模型入口做一次硬约束，避免旧摘要/旧消息回灌成本地未读。
        let unread_count = if visible_after_seq > 0 && s.max_conversation_seq <= visible_after_seq {
            0
        } else {
            s.unread_count
        };
        let last_read_seq = s.last_read_seq.max(visible_after_seq);
        Self {
            conversation_id: s.conversation_id,
            conversation_type: ConversationType::from(s.conversation_type.as_str()),
            business_type,
            channel_id: s.channel_id,
            display_name: s.display_name,
            avatar_url: s.avatar_url,
            unread_count,
            max_seq: s.max_conversation_seq,
            visible_after_seq,
            last_read_seq,
            peer_read_seq,
            last_message_id: last_message.as_ref().and_then(|m| {
                if m.message_id.trim().is_empty() {
                    None
                } else {
                    Some(m.message_id.clone())
                }
            }),
            last_sender_id: last_message.as_ref().and_then(|m| {
                if m.sender_id.trim().is_empty() {
                    None
                } else {
                    Some(m.sender_id.clone())
                }
            }),
            last_message_at: last_message
                .as_ref()
                .and_then(|m| if m.time > 0 { Some(m.time) } else { None }),
            last_message_preview: last_message.as_ref().and_then(|m| {
                if m.text.trim().is_empty() {
                    None
                } else {
                    Some(m.text.clone())
                }
            }),
            last_message,
            updated_at,
            created_at,
            last_sender_nickname: String::new(),
            last_sender_avatar_url: String::new(),
            is_pinned: s.is_pinned,
            is_muted: s.is_muted,
            is_mention_only: s.is_mention_only,
            is_archived: s.is_archived,
            members_count: (s.member_count.max(0) as u32).max(member_preview.len() as u32),
            participant_version: s.participant_version,
            member_preview,
            participants: Vec::new(),
            draft: if s.draft.trim().is_empty() {
                None
            } else {
                Some(s.draft.clone())
            },
            mention_count: 0,
            mention_me: false,
            badge: None,
            role: None,
            ext: {
                let mut ext = s.attributes.clone();
                ext.insert("peer_read_seq".to_string(), peer_read_seq.to_string());
                crate::domain::set_local_cleared_through_seq(&mut ext, visible_after_seq);
                if s.user_settings_version > 0 {
                    ext.insert(
                        crate::domain::EXT_USER_SETTINGS_VERSION.to_string(),
                        s.user_settings_version.to_string(),
                    );
                }
                // 老服务端不带这一项：不写，本地已有的记录在合并时保留。
                if let Some(notify_all) = s.notify_all {
                    crate::domain::set_notify_all_in(&mut ext, notify_all);
                }
                ext.insert(
                    crate::domain::EXT_SETTINGS_DIRTY.to_string(),
                    "0".to_string(),
                );
                ext
            },
            ..Default::default()
        }
    }
}

/// 本地会话写回 proto ConversationSummary（持久化/回写服务端用）。
impl From<&Conversation> for ConversationSummary {
    fn from(conversation: &Conversation) -> Self {
        let mut attributes = conversation.ext.clone();
        attributes.retain(|key, _| !key.starts_with("_local."));
        attributes.insert(
            "peer_read_seq".to_string(),
            conversation.peer_read_seq.to_string(),
        );
        if !conversation.business_type.trim().is_empty() {
            attributes.insert(
                "business_type".to_string(),
                conversation.business_type.clone(),
            );
        }
        ConversationSummary {
            conversation_id: conversation.conversation_id.clone(),
            conversation_type: conversation.conversation_type.as_str().to_string(),
            channel_id: conversation.channel_id.clone(),
            display_name: conversation.display_name.clone(),
            avatar_url: conversation.avatar_url.clone(),
            unread_count: conversation.unread_count,
            max_conversation_seq: conversation.max_seq,
            visible_after_conversation_seq: conversation.visible_after_seq,
            last_read_seq: conversation.last_read_seq,
            is_muted: conversation.is_muted,
            is_mention_only: conversation.is_mention_only,
            notify_all: crate::domain::conversation_user_settings::notify_all_in(&conversation.ext),
            is_pinned: conversation.is_pinned,
            is_archived: conversation.is_archived,
            updated_at: u64_to_proto_ms(conversation.updated_at),
            created_at: u64_to_proto_ms(conversation.created_at),
            member_count: conversation.members_count as i32,
            participant_version: conversation.participant_version,
            member_preview: conversation
                .member_preview
                .clone()
                .into_iter()
                .map(Into::into)
                .collect(),
            draft: conversation.draft.clone().unwrap_or_default(),
            last_message: conversation
                .last_message
                .as_ref()
                .map(message_preview_to_proto),
            attributes,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_conversion_populates_persisted_last_message_fields() {
        let conversation = Conversation::from(ConversationSummary {
            conversation_id: "conv-1".to_string(),
            conversation_type: "single".to_string(),
            max_conversation_seq: 7,
            last_message: Some(MessagePreview {
                message_id: "msg-7".to_string(),
                sender_id: "u2".to_string(),
                text: "latest".to_string(),
                created_at: 12_345,
                ..Default::default()
            }),
            ..Default::default()
        });

        assert_eq!(conversation.last_message_id.as_deref(), Some("msg-7"));
        assert_eq!(conversation.last_sender_id.as_deref(), Some("u2"));
        assert_eq!(conversation.last_message_preview.as_deref(), Some("latest"));
        assert_eq!(conversation.last_message_at, Some(12_345));
    }
    #[test]
    fn summary_conversion_drops_impossible_peer_read_seq() {
        let mut summary = ConversationSummary {
            conversation_id: "conv-1".to_string(),
            conversation_type: "single".to_string(),
            max_conversation_seq: 7,
            ..Default::default()
        };
        summary
            .attributes
            .insert("peer_read_seq".to_string(), "999999".to_string());

        let conversation = Conversation::from(summary);

        assert_eq!(conversation.peer_read_seq, 0);
        assert_eq!(
            conversation.ext.get("peer_read_seq").map(String::as_str),
            Some("0")
        );
    }

    #[test]
    fn summary_written_back_drops_local_attributes() {
        let mut conversation = Conversation::from_conversation_id("conv-1".to_string());
        conversation
            .ext
            .insert("_local.read_intent".to_string(), "9".to_string());
        assert!(
            ConversationSummary::from(&conversation)
                .attributes
                .keys()
                .all(|name| !name.starts_with("_local."))
        );
    }
}
