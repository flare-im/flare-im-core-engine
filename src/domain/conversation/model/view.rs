use std::collections::HashMap;

use super::{
    Conversation, ConversationLocalState, ConversationParticipant, ConversationType,
    ConversationUnreadState,
};
use crate::domain::{DisplayName, MessagePreviewElem};

/// Published conversation query result. The query assembler resolves all display fields.
#[derive(Clone, Debug)]
pub struct ConversationView {
    pub conversation_id: String,
    pub conversation_type: ConversationType,
    pub business_type: String,
    pub channel_id: String,
    pub members_count: u32,
    pub display_name: String,
    pub title: DisplayName,
    pub avatar_url: String,
    /// This device's cached copy of `avatar_url`, filled on read; `None` until it is cached.
    pub avatar_local_path: Option<String>,
    pub remark: Option<String>,
    pub description: Option<String>,
    pub last_message_id: Option<String>,
    pub last_sender_id: Option<String>,
    pub last_message_at: Option<u64>,
    pub last_message_preview: Option<String>,
    pub last_message: Option<MessagePreviewElem>,
    pub last_sender_nickname: String,
    pub last_sender: Option<DisplayName>,
    pub last_sender_avatar_url: String,
    pub unread_count: u32,
    pub last_read_seq: u64,
    pub peer_read_seq: u64,
    pub max_seq: u64,
    pub visible_after_seq: u64,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub is_mention_only: Option<bool>,
    pub notify_all: bool,
    pub is_archived: bool,
    pub version: u64,
    pub updated_at: u64,
    pub created_at: u64,
    pub updated_at_ts: Option<u64>,
    pub ext: HashMap<String, String>,
    pub participant_version: u64,
    pub member_preview: Vec<ConversationParticipantView>,
    pub draft: Option<String>,
    pub mention_count: u32,
    pub mention_me: bool,
    pub unread_state: ConversationUnreadState,
    pub badge: Option<String>,
    pub role: Option<String>,
    pub participants: Vec<ConversationParticipantView>,
    pub local_state: ConversationLocalState,
}

impl ConversationView {
    pub(crate) fn visibility_floor(&self) -> u64 {
        crate::domain::conversation::policy::local_clear::visibility_floor(
            &self.ext,
            self.visible_after_seq,
        )
    }

    pub(crate) fn from_record(record: Conversation) -> Self {
        let Conversation {
            conversation_id,
            conversation_type,
            business_type,
            channel_id,
            members_count,
            display_name,
            avatar_url,
            account,
            description,
            last_message_id,
            last_sender_id,
            last_message_at,
            last_message_preview,
            last_message,
            last_sender_nickname,
            last_sender_avatar_url,
            unread_count,
            last_read_seq,
            peer_read_seq,
            max_seq,
            visible_after_seq,
            is_pinned,
            is_muted,
            is_mention_only,
            is_archived,
            version,
            updated_at,
            created_at,
            updated_at_ts,
            ext,
            participant_version,
            member_preview,
            draft,
            mention_count,
            mention_me,
            badge,
            participants,
            local_state,
        } = record;
        Self {
            conversation_id,
            conversation_type,
            business_type,
            channel_id,
            members_count,
            display_name,
            title: Default::default(),
            avatar_url,
            avatar_local_path: None,
            remark: account.remark,
            description,
            last_message_id,
            last_sender_id,
            last_message_at,
            last_message_preview,
            last_message,
            last_sender_nickname,
            last_sender: Default::default(),
            last_sender_avatar_url,
            unread_count,
            last_read_seq,
            peer_read_seq,
            max_seq,
            visible_after_seq,
            is_pinned,
            is_muted,
            is_mention_only,
            notify_all: Default::default(),
            is_archived,
            version,
            updated_at,
            created_at,
            updated_at_ts,
            ext,
            participant_version,
            member_preview: member_preview
                .into_iter()
                .map(|member| {
                    ConversationParticipantView::from_participant(member, DisplayName::default())
                })
                .collect(),
            draft,
            mention_count,
            mention_me,
            unread_state: Default::default(),
            badge,
            role: account.role,
            participants: participants
                .into_iter()
                .map(|member| {
                    ConversationParticipantView::from_participant(member, DisplayName::default())
                })
                .collect(),
            local_state,
        }
    }
}

impl Default for ConversationView {
    fn default() -> Self {
        Self::from_record(Conversation::default())
    }
}

/// A conversation member and its display name for the active account.
#[derive(Clone, Debug, Default)]
pub struct ConversationParticipantView {
    pub user_id: String,
    pub roles: Vec<String>,
    pub muted: bool,
    pub pinned: bool,
    pub attributes: HashMap<String, String>,
    pub joined_at: u64,
    pub nickname: String,
    pub name: DisplayName,
}

impl ConversationParticipantView {
    fn from_participant(participant: ConversationParticipant, name: DisplayName) -> Self {
        let ConversationParticipant {
            user_id,
            roles,
            muted,
            pinned,
            attributes,
            joined_at,
            nickname,
        } = participant;
        Self {
            user_id,
            roles,
            muted,
            pinned,
            attributes,
            joined_at,
            nickname,
            name,
        }
    }
}
