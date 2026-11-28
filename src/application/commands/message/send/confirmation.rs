use super::*;

impl MessageSendUseCase {
    /// Waits until the server confirms a message that `send` queued, or the send fails
    /// terminally. Times out with `OperationTimeout`; the message stays queued and keeps
    /// retrying either way.
    pub async fn await_confirmation(
        &self,
        key: &crate::domain::MessageKey,
        timeout: std::time::Duration,
    ) -> Result<crate::domain::SendConfirmation> {
        use crate::domain::SendConfirmation;
        use crate::events::{SdkEventKind, SyncNotify};
        if self.current_user_id().await? != key.sender_id {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.not_found",
            ));
        }
        // Subscribe before the first read so a confirmation landing in between is seen.
        let mut events = self.bus.subscribe_kind(SdkEventKind::Message);
        let wait = async {
            if let Some(done) = self.confirmation_state(key).await? {
                return Ok(done);
            }
            loop {
                let event = events.recv().await.map_err(|_| {
                    CoreSdkError::localized(ErrorCode::NotConnected, "sdk.message.session_changed")
                })?;
                match event {
                    SdkEvent::Message(MessageEvent::SendFailed { client_msg_id, .. })
                        if client_msg_id == key.client_msg_id => {}
                    SdkEvent::Message(MessageEvent::SendAck { ack })
                        if ack.client_msg_id == key.client_msg_id
                            && ack.conversation_id == key.conversation_id => {}
                    // Missed events after a lag: the committed row is still authoritative.
                    SdkEvent::Sync(SyncNotify::ResyncNeeded { .. }) => {}
                    _ => continue,
                }
                if let Some(done) = self.confirmation_state(key).await? {
                    return Ok(done);
                }
            }
        };
        with_timeout(self.clock, timeout, wait).await.map_err(|_| {
            CoreSdkError::localized(ErrorCode::OperationTimeout, "sdk.message.confirm_timeout")
        })?
    }

    pub(super) async fn confirmation_state(
        &self,
        key: &crate::domain::MessageKey,
    ) -> Result<Option<crate::domain::SendConfirmation>> {
        use crate::domain::SendConfirmation;
        let Some(message) = self.store.get_by_message_key(key).await? else {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.not_found",
            ));
        };
        let state = &message.local_state;
        Ok(if state.failed {
            Some(SendConfirmation::Failed {
                reason: "send failed".to_owned(),
            })
        } else if !state.sending && !state.is_local && !message.server_id.is_empty() {
            Some(SendConfirmation::Persisted {
                server_id: message.server_id,
                conversation_seq: message.conversation_seq,
            })
        } else {
            None
        })
    }
}
