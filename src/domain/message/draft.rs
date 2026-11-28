use crate::domain::message::model::IMMessage;
use crate::domain::util::id;
use crate::domain::{MessageActor, MessageContentPolicy};
use crate::error::{CoreSdkError, ErrorCode, Result};

pub struct MessageDraftService {
    content_policy: MessageContentPolicy,
}

impl Default for MessageDraftService {
    fn default() -> Self {
        Self {
            content_policy: MessageContentPolicy,
        }
    }
}

impl MessageDraftService {
    pub fn prepare_outbound_identity(
        &self,
        actor: &MessageActor,
        mut message: IMMessage,
    ) -> Result<IMMessage> {
        if message.conversation_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversation_id is empty",
            ));
        }
        if message.client_msg_id.trim().is_empty() {
            message.client_msg_id = id::generate_client_msg_id();
        }
        if message.sender_id.trim().is_empty() || message.sender_id != actor.user_id {
            message.sender_id = actor.user_id.clone();
        }
        if message.created_at == 0 {
            message.created_at = id::now_millis();
        }
        if message.client_created_at == 0 {
            message.client_created_at = message.created_at;
        }
        Ok(message)
    }

    pub fn validate_outbound_message(&self, message: &IMMessage) -> Result<()> {
        self.content_policy.validate_outbound_message(message)
    }

    pub fn prepare_outbound_message(
        &self,
        actor: &MessageActor,
        message: IMMessage,
    ) -> Result<IMMessage> {
        let message = self.prepare_outbound_identity(actor, message)?;
        self.validate_outbound_message(&message)?;
        Ok(message)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/message/draft/tests.rs"]
mod tests;
