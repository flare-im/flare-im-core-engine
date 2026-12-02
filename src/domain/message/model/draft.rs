use crate::domain::MessageActor;
use crate::domain::message::model::IMMessage;
use crate::error::{CoreSdkError, ErrorCode, Result};

pub struct MessageDraftService;

impl MessageDraftService {
    pub fn prepare_outbound_identity(
        &self,
        actor: &MessageActor,
        clock: &dyn crate::domain::link::port::Clock,
        new_client_id: impl FnOnce() -> String,
        mut message: IMMessage,
    ) -> Result<IMMessage> {
        if message.conversation_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversation_id is empty",
            ));
        }
        if message.client_msg_id.trim().is_empty() {
            message.client_msg_id = new_client_id();
        }
        if message.sender_id.trim().is_empty() || message.sender_id != actor.user_id {
            message.sender_id = actor.user_id.clone();
        }
        if message.created_at == 0 {
            message.created_at = clock.now_ms();
        }
        if message.client_created_at == 0 {
            message.client_created_at = message.created_at;
        }
        Ok(message)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/model/draft/tests.rs"]
mod tests;
