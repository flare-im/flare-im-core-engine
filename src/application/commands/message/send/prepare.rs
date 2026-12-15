use super::*;
use crate::domain::message::model::MessageType;
use crate::domain::message::model::retention::{
    MAX_RETAINED_IMAGE_BYTES, MAX_RETAINED_TEXT_BYTES, after_read_policy, invalid_retained_content,
    retained_image_valid,
};
use flare_im_core_protocol::common::{ImageContent, TextContent, message_content::Content};

/// Only the pending outbox needs the body. Do not pass images to a reusable upload or
/// leave a second copy in the projection, preview, extension or pending-source fields.
pub(super) fn prepare_after_read(message: &mut IMMessage) -> Result<()> {
    let policy = after_read_policy(message.message_type)?;
    if message.retention_policy.as_ref() != Some(&policy) {
        return Err(invalid_retained_content());
    }
    let content = match (
        message.message_type,
        message.content.as_ref(),
        message.local_state.pending_uploads.as_slice(),
    ) {
        (MessageType::Text, Some(Elem::Text(text)), [])
            if !text.text.trim().is_empty()
                && text.text.len() <= MAX_RETAINED_TEXT_BYTES
                && text.mentions.is_empty() =>
        {
            Content::Text(TextContent {
                text: text.text.clone(),
                ..Default::default()
            })
        }
        (MessageType::Image, Some(Elem::Image(_)), [MediaSource::Blob(locator)])
            if locator.starts_with("data:")
                && locator.len() <= MAX_RETAINED_IMAGE_BYTES * 4 / 3 + 256 =>
        {
            let (bytes, _) = decode_data_media_source(locator, Default::default())?;
            if !retained_image_valid(&bytes) {
                return Err(invalid_retained_content());
            }
            Content::Image(ImageContent {
                inline_content: bytes,
                ..Default::default()
            })
        }
        _ => return Err(invalid_retained_content()),
    };
    crate::domain::enforce_retention_visibility(message);
    message.attributes.clear();
    message.reply_to = None;
    message.thread_id = None;
    message.encode_retained_content(content);
    Ok(())
}

impl MessageSendUseCase {
    pub(super) async fn prepare_outbound_identity(
        &self,
        mut message: IMMessage,
    ) -> Result<IMMessage> {
        let actor = self.actor().await?;
        if let Some(rewrite) = ConversationIdentityService::canonicalize_single_chat_message(
            &mut message,
            &actor.user_id,
        ) {
            self.store
                .rewrite_conversation_id(&rewrite.from, &rewrite.to)
                .await?;
            self.conversation_store
                .merge_conversation_identity(&rewrite.from, &rewrite.to)
                .await?;
        }
        self.draft_service.prepare_outbound_identity(
            &actor,
            self.clock,
            self.new_client_id,
            message,
        )
    }
}
