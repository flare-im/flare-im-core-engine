use std::collections::HashMap;

use flare_im_core_protocol::common::{MessageRetentionPolicy, OfflinePushInfo};

use crate::domain::content::model::message_elem::Elem;
use crate::domain::conversation::model::ConversationType;
use crate::domain::media::MediaSource;
use crate::domain::message::model::{
    IMMessage, MessageLocalState, MessageSource, MessageStatus, MessageType,
};

/// A new outgoing message, before allocating local state or receiving a server result.
pub(crate) struct SendMessageCommand {
    client_msg_id: String,
    conversation_id: String,
    conversation_type: ConversationType,
    channel_id: String,
    source: MessageSource,
    client_created_at: u64,
    message_type: MessageType,
    content: Option<Elem>,
    encoded_content: Vec<u8>,
    text_preview: String,
    sender_name: String,
    sender_avatar: String,
    reply_to: Option<String>,
    quote_preview: Option<String>,
    thread_id: Option<String>,
    mention_users: Vec<String>,
    mention_all: bool,
    offline_push_info: Option<OfflinePushInfo>,
    retention_policy: Option<MessageRetentionPolicy>,
    attributes: HashMap<String, String>,
    extensions: HashMap<String, Vec<u8>>,
    /// Local sources the content names; `send` uploads them first.
    pending_uploads: Vec<MediaSource>,
    /// Pictures go up as picked (「原图」).
    send_original: bool,
}

impl From<IMMessage> for SendMessageCommand {
    fn from(input: IMMessage) -> Self {
        Self {
            client_msg_id: input.client_msg_id,
            conversation_id: input.conversation_id,
            conversation_type: input.conversation_type,
            channel_id: input.channel_id,
            source: input.source,
            client_created_at: input.client_created_at,
            message_type: input.message_type,
            content: input.content,
            encoded_content: input.encoded_content,
            text_preview: input.text_preview,
            sender_name: input.sender_name,
            sender_avatar: input.sender_avatar,
            reply_to: input.reply_to,
            quote_preview: input.quote_preview,
            thread_id: input.thread_id,
            mention_users: input.mention_users,
            mention_all: input.mention_all,
            offline_push_info: input.offline_push_info,
            retention_policy: input.retention_policy,
            attributes: input.attributes,
            extensions: input.extensions,
            pending_uploads: input.local_state.pending_uploads,
            send_original: input.local_state.send_original,
        }
    }
}

impl From<SendMessageCommand> for IMMessage {
    fn from(command: SendMessageCommand) -> Self {
        Self {
            server_id: String::new(),
            client_msg_id: command.client_msg_id,
            conversation_id: command.conversation_id,
            conversation_type: command.conversation_type,
            channel_id: command.channel_id,
            sender_id: String::new(),
            source: command.source,
            conversation_seq: 0,
            created_at: command.client_created_at,
            client_created_at: command.client_created_at,
            message_type: command.message_type,
            content: command.content,
            encoded_content: command.encoded_content,
            text_preview: command.text_preview,
            sender_name: command.sender_name,
            sender_avatar: command.sender_avatar,
            sender_avatar_local_path: None,
            sender_display_name: String::new(),
            sender: Default::default(),
            reply_to: command.reply_to,
            quote_preview: command.quote_preview,
            thread_id: command.thread_id,
            status: MessageStatus::Created,
            is_read: false,
            is_recalled: false,
            is_edited: false,
            retention_policy: command.retention_policy,
            retention_state: None,
            mention_users: command.mention_users,
            mention_all: command.mention_all,
            offline_push_info: command.offline_push_info,
            attributes: command.attributes,
            extensions: command.extensions,
            reactions: Vec::new(),
            version: 0,
            updated_at: 0,
            local_state: MessageLocalState {
                pending_uploads: command.pending_uploads,
                send_original: command.send_original,
                ..Default::default()
            },
        }
    }
}
