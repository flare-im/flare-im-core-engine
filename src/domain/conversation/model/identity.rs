use crate::domain::Conversation;
use crate::domain::conversation::model::ConversationType;
use crate::domain::conversation::model::id as conversation_id;
use crate::domain::message::model::IMMessage;
use crate::error::{CoreSdkError, ErrorCode, Result};

pub struct ConversationIdentityService;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationIdRewrite {
    pub from: String,
    pub to: String,
}

impl ConversationIdentityService {
    pub fn outgoing_conversation(message: &IMMessage) -> Option<Conversation> {
        let conversation_id = message.conversation_id.trim();
        if conversation_id.is_empty() {
            return None;
        }
        let conversation_type = message.conversation_type;
        if matches!(conversation_type, ConversationType::Unspecified) {
            return None;
        }

        let channel_id = message.channel_id.trim();
        if channel_id.is_empty() {
            return None;
        }

        let business_type = message
            .attributes
            .get("business_type")
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| conversation_type.as_str());

        let mut conversation = Self.build_local_conversation(
            conversation_id,
            Some(channel_id),
            conversation_type,
            business_type,
            channel_id.to_string(),
        );
        conversation.updated_at = message.created_at;
        conversation.created_at = conversation.updated_at;
        Some(conversation)
    }

    pub fn resolve_conversation_id(
        &self,
        current_user_id: &str,
        source_id: &str,
        conversation_type: &ConversationType,
    ) -> Result<String> {
        let current_user_id = current_user_id.trim();
        let source_id = source_id.trim();
        if requires_current_user(conversation_type) && current_user_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "当前用户不能为空",
            ));
        }
        if requires_source_id(conversation_type) && source_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "会话来源不能为空",
            ));
        }

        let conversation_id = match conversation_type {
            ConversationType::Single => {
                conversation_id::generate_single_chat_conversation_id(current_user_id, source_id)
            }
            ConversationType::Group => conversation_id::generate_group_conversation_id(source_id),
            ConversationType::Ai => {
                conversation_id::generate_ai_conversation_id(current_user_id, source_id)
            }
            ConversationType::Customer => {
                conversation_id::generate_customer_conversation_id(current_user_id, source_id)
            }
            ConversationType::System => {
                conversation_id::generate_system_conversation_id(source_id, None)
            }
            ConversationType::Temp => conversation_id::generate_temp_conversation_id(),
            ConversationType::Channel => {
                conversation_id::generate_channel_conversation_id(source_id)
            }
            ConversationType::Broadcast => {
                conversation_id::generate_broadcast_conversation_id(source_id)
            }
            _ => {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "不支持的会话类型",
                ));
            }
        };
        if conversation_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "生成的 conversationId 为空",
            ));
        }
        if let Err(error) = conversation_id::validate_conversation_id(&conversation_id) {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                format!("生成的 conversationId 非法: {error}"),
            ));
        }
        Ok(conversation_id)
    }

    /// 单聊 `channel_id` 须为对端 user_id。历史壳层可能误存为当前用户 id 或昵称等非 id 字符串。
    pub fn repair_single_chat_channel(
        conversation: &mut Conversation,
        current_user_id: &str,
        peer_hint: Option<&str>,
    ) -> bool {
        if !conversation.conversation_type.is_single_chat_conversation()
            || is_user_inbox(&conversation.conversation_id)
        {
            return false;
        }
        let me = current_user_id.trim();
        if me.is_empty() {
            return false;
        }
        if let Some(peer) = peer_hint
            .map(str::trim)
            .filter(|p| !p.is_empty() && *p != me)
        {
            if conversation.channel_id != peer {
                conversation.channel_id = peer.to_string();
                return true;
            }
            return false;
        }
        let ch = single_chat_channel_peer(&conversation.conversation_id, &conversation.channel_id);
        if !ch.is_empty() && ch != me {
            return false;
        }
        if let Some(sender) = conversation
            .last_sender_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != me)
        {
            conversation.channel_id = sender.to_string();
            return true;
        }
        false
    }

    pub fn canonicalize_single_chat_conversation(
        conversation: &mut Conversation,
        current_user_id: &str,
    ) -> Option<ConversationIdRewrite> {
        if !conversation.conversation_type.is_single_chat_conversation() {
            return None;
        }
        // 同 canonicalize_single_chat_message：会话 ID 的类型前缀比 conversation_type
        // 字段更可信，后者会被下发链路上的任何一环填错。
        if conversation_id::is_group_chat_conversation(&conversation.conversation_id)
            || is_user_inbox(&conversation.conversation_id)
        {
            return None;
        }
        let me = current_user_id.trim();
        if me.is_empty() {
            return None;
        }
        let peer = single_chat_peer_from_parts(
            me,
            single_chat_channel_peer(&conversation.conversation_id, &conversation.channel_id),
            conversation.last_sender_id.as_deref().unwrap_or_default(),
        )
        .or_else(|| single_chat_peer_from_members(me, conversation))?;
        conversation.channel_id = peer.clone();
        let canonical = conversation_id::generate_single_chat_conversation_id(me, &peer);
        let old = conversation.conversation_id.trim().to_string();
        conversation.conversation_id = canonical.clone();
        if old.is_empty() || old == canonical {
            return None;
        }
        Some(ConversationIdRewrite {
            from: old,
            to: canonical,
        })
    }

    pub fn canonicalize_single_chat_message(
        message: &mut IMMessage,
        current_user_id: &str,
    ) -> Option<ConversationIdRewrite> {
        let conversation_type = message.conversation_type;
        if !conversation_type.is_single_chat_conversation() {
            return None;
        }
        // 会话 ID 自带类型前缀（2A…=群聊），它比消息上的 conversation_type 更可信：
        // 后者是每条消息各带一份的冗余副本，缺省或填错时会被服务端按默认值补成单聊。
        // 只信它的话，一条群消息就会被判成单聊，进而把**整个群会话**合并进某个
        // 单聊会话（实测群会话连同消息一起从列表里消失，moved=1）。
        // ID 是会话身份本身，不会因为某条消息填错而改变——用它兜住这类误判。
        if conversation_id::is_group_chat_conversation(&message.conversation_id)
            || is_user_inbox(&message.conversation_id)
        {
            return None;
        }
        let me = current_user_id.trim();
        if me.is_empty() {
            return None;
        }
        let peer = single_chat_peer_from_parts(
            me,
            single_chat_channel_peer(&message.conversation_id, &message.channel_id),
            &message.sender_id,
        )?;
        message.channel_id = peer.clone();
        let canonical = conversation_id::generate_single_chat_conversation_id(me, &peer);
        let old = message.conversation_id.trim().to_string();
        message.conversation_id = canonical.clone();
        if old.is_empty() || old == canonical {
            return None;
        }
        Some(ConversationIdRewrite {
            from: old,
            to: canonical,
        })
    }

    pub fn merge_or_create(
        &self,
        existing: Option<Conversation>,
        conversation_id: String,
        current_user_id: &str,
        source_id: &str,
        conversation_type: &ConversationType,
    ) -> (Conversation, bool) {
        match existing {
            Some(mut conversation) => {
                let mut needs_persist = false;
                if conversation.channel_id.is_empty() {
                    conversation.channel_id = source_id.to_string();
                    needs_persist = true;
                }
                if Self::repair_single_chat_channel(
                    &mut conversation,
                    current_user_id,
                    Some(source_id),
                ) {
                    needs_persist = true;
                }
                (conversation, needs_persist)
            }
            None => {
                let mut summary = Conversation::from_conversation_id(conversation_id);
                summary.conversation_type = *conversation_type;
                summary.channel_id = source_id.to_string();
                // 新建会话不带名字：source_id 是对端或群的 id，不是名字。
                summary.business_type = conversation_type.as_str().to_string();
                (summary, true)
            }
        }
    }

    pub fn build_local_conversation(
        &self,
        conversation_id: &str,
        display_name: Option<&str>,
        conversation_type: ConversationType,
        business_type: &str,
        channel_id: String,
    ) -> Conversation {
        let mut summary = Conversation::from_conversation_id(conversation_id.to_string());
        summary.conversation_type = conversation_type;
        summary.business_type = business_type.to_string();
        summary.display_name = crate::domain::business_name(
            display_name.unwrap_or_default(),
            &[&channel_id, conversation_id],
        );
        summary.channel_id = channel_id;
        summary
    }
}

/// Prefix of a user inbox id (`inbox:<user_id>`).
///
/// A user inbox is a per-user delivery channel for notices that have no conversation yet.
/// It is never listed as a conversation and never repaired or merged into a single chat.
pub const USER_INBOX_PREFIX: &str = "inbox:";

/// Whether `conversation_id` names a user inbox (any owner, including a foreign or empty one).
///
/// Identity repair keeps every inbox route as-is: rewriting would conceal a misrouted notice
/// and manufacture a single-chat merge. Recipient authorization belongs to the server/handler.
pub fn is_user_inbox(conversation_id: &str) -> bool {
    conversation_id.trim().starts_with(USER_INBOX_PREFIX)
}

/// The inbox id of `user_id`.
pub fn user_inbox_id(user_id: &str) -> String {
    format!("{USER_INBOX_PREFIX}{user_id}")
}

/// The owner of a user inbox id, or `None` when `conversation_id` is not an inbox.
pub fn user_inbox_owner(conversation_id: &str) -> Option<&str> {
    conversation_id.trim().strip_prefix(USER_INBOX_PREFIX)
}

/// Local conversation shells can expose the CID as a temporary route. It is
/// not a peer identity and must never be used to derive a new single-chat CID.
fn single_chat_channel_peer<'a>(conversation_id: &str, channel_id: &'a str) -> &'a str {
    let channel_id = channel_id.trim();
    if channel_id == conversation_id.trim()
        && conversation_id::is_single_chat_conversation(channel_id)
    {
        return "";
    }
    channel_id
}

fn single_chat_peer_from_parts(
    current_user_id: &str,
    channel_id: &str,
    sender_id: &str,
) -> Option<String> {
    for candidate in [channel_id, sender_id] {
        let candidate = candidate.trim();
        if !candidate.is_empty() && candidate != current_user_id {
            return Some(candidate.to_string());
        }
    }
    None
}

/// Single chats where the local user sent the last message — or summaries the
/// server returns without `channel_id` — cannot reveal the peer from
/// `channel_id`/`last_sender_id` alone (both resolve to the current user). Fall
/// back to the membership preview / participant list: the peer is the one member
/// that isn't the current user. Without this, such a summary keeps its
/// server-assigned id and survives as a duplicate row alongside the canonical
/// one, so the conversation list shows an empty "no message" row.
fn single_chat_peer_from_members(
    current_user_id: &str,
    conversation: &Conversation,
) -> Option<String> {
    conversation
        .member_preview
        .iter()
        .chain(conversation.participants.iter())
        .map(|member| member.user_id.trim())
        .find(|user_id| !user_id.is_empty() && *user_id != current_user_id)
        .map(str::to_string)
}

fn requires_current_user(conversation_type: &ConversationType) -> bool {
    matches!(
        conversation_type,
        ConversationType::Single | ConversationType::Ai | ConversationType::Customer
    )
}

fn requires_source_id(conversation_type: &ConversationType) -> bool {
    !matches!(conversation_type, ConversationType::Temp)
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/conversation/model/identity/tests.rs"]
mod tests;
