use std::time::Duration;

use crate::domain::message::port::MessageTransportPort;
use crate::domain::{MessageStore, MessageTransportAction};
use crate::error::Result;

const TIMEOUT_SECS: u64 = 15;

pub struct RecallMessageCommand {
    pub conversation_id: String,
    pub server_msg_id: String,
}

impl RecallMessageCommand {
    pub(crate) async fn execute(
        &self,
        sender: &dyn MessageTransportPort,
        store: &dyn MessageStore,
    ) -> Result<()> {
        let action = MessageTransportAction::Recall {
            conversation_id: self.conversation_id.clone(),
            server_msg_id: self.server_msg_id.clone(),
        };
        sender
            .send_action(&action, Duration::from_secs(TIMEOUT_SECS))
            .await?;
        store
            .update_status(
                &self.server_msg_id,
                flare_proto::common::MessageStatus::Recalled as i32,
            )
            .await?;
        Ok(())
    }
}
