//! Reactions and delete-for-me while the link is down: the command applies them locally first,
//! this queue keeps them in the account store until the server answers and sends them again
//! whenever the link comes back.
//!
//! Only the final state per target is kept ([`queue_pending_action`]), so a toggle made while
//! offline that ends where it started sends nothing. An action stays queued until the server
//! takes or refuses it: a frame written into a dying connection is sent again on the next one.
//! A reaction is a per-user state on the server, so sending it twice still leaves one reaction.
//! A refused reaction is undone locally; a refused delete-for-me stays hidden, since it only
//! changes this user's own view.

use std::sync::Arc;
use std::time::Duration;

use crate::domain::message::model::ReactionAction;
use crate::domain::message::port::MessageTransportPort;
use crate::domain::{
    MessageActionQueuePort, MessageStore, MessageTransportAction, PendingAction, SyncCursorStore,
    queue_pending_action,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, SdkEvent};

/// The pending actions, as JSON, in the account's key-value store.
const PENDING_KEY: &str = "message_actions:pending";
/// How long one send waits for the server's answer. A healthy link answers well within it; past
/// it the action stays queued for the next link.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct MessageActionQueue {
    sender: Arc<dyn MessageTransportPort>,
    store: Arc<dyn SyncCursorStore>,
    messages: Arc<dyn MessageStore>,
    bus: Option<EventBus>,
    /// One submit or replay at a time: the same action is never on the wire twice at once.
    turn: tokio::sync::Mutex<()>,
}

impl MessageActionQueue {
    pub(crate) fn new(
        sender: Arc<dyn MessageTransportPort>,
        store: Arc<dyn SyncCursorStore>,
        messages: Arc<dyn MessageStore>,
        bus: Option<EventBus>,
    ) -> Self {
        Self {
            sender,
            store,
            messages,
            bus,
            turn: tokio::sync::Mutex::new(()),
        }
    }

    /// The link is up: send what is pending.
    pub(crate) async fn replay(&self) {
        let _turn = self.turn.lock().await;
        let result = match self.load().await {
            Ok(mut pending) => self.flush(&mut pending, None).await,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            tracing::warn!(%error, "sending the pending message actions failed");
        }
    }

    async fn load(&self) -> Result<Vec<PendingAction>> {
        let Some(raw) = self.store.get_raw(PENDING_KEY).await? else {
            return Ok(Vec::new());
        };
        Ok(serde_json::from_str(&raw).unwrap_or_else(|error| {
            tracing::warn!(%error, "dropping unreadable pending message actions");
            Vec::new()
        }))
    }

    async fn save(&self, pending: &[PendingAction]) -> Result<()> {
        let raw = serde_json::to_string(pending).map_err(|error| {
            CoreSdkError::localized(ErrorCode::EncodingError, error.to_string())
        })?;
        self.store.save_raw(PENDING_KEY, &raw).await
    }

    /// Sends `pending` oldest first and stops at the first send whose outcome is open. Returns the
    /// server's refusal of `own`.
    async fn flush(
        &self,
        pending: &mut Vec<PendingAction>,
        own: Option<&MessageTransportAction>,
    ) -> Result<()> {
        let mut own_refusal = None;
        while let Some(next) = pending.first_mut() {
            // Recorded before the frame leaves: after a crash the action counts as possibly held.
            let was_attempted = std::mem::replace(&mut next.attempted, true);
            let action = next.action.clone();
            self.save(pending).await?;
            match self
                .sender
                .send_action_confirmed(&action, ANSWER_TIMEOUT)
                .await
            {
                Ok(()) => {}
                Err(error) if error.code() == Some(ErrorCode::NotConnected) => {
                    // Nothing was written: the server cannot hold it.
                    pending[0].attempted = was_attempted;
                    self.save(pending).await?;
                    break;
                }
                Err(error) if outcome_open(&error) => {
                    tracing::debug!(%error, "message action kept for the next link");
                    break;
                }
                Err(refusal) => {
                    tracing::warn!(error = %refusal, "the server refused a message action");
                    // A refused delete-for-me stays hidden: it only changes this user's view.
                    if let MessageTransportAction::Reaction { .. } = &action {
                        self.undo(&action).await;
                        if own == Some(&action) {
                            own_refusal = Some(refusal);
                        }
                    }
                }
            }
            pending.remove(0);
            self.save(pending).await?;
        }
        own_refusal.map_or(Ok(()), Err)
    }

    /// Takes back a refused reaction.
    async fn undo(&self, action: &MessageTransportAction) {
        let MessageTransportAction::Reaction {
            conversation_id,
            server_msg_id,
            user_id,
            emoji,
            action,
        } = action
        else {
            return;
        };
        let reverse = if *action == ReactionAction::Add as i32 {
            ReactionAction::Remove
        } else {
            ReactionAction::Add
        } as i32;
        if let Err(error) = self
            .messages
            .apply_reaction(conversation_id, server_msg_id, user_id, emoji, reverse)
            .await
        {
            tracing::warn!(%error, "undoing a refused reaction failed");
            return;
        }
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::ReactionChanged {
                conversation_id: conversation_id.clone(),
                server_msg_id: server_msg_id.clone(),
                user_id: user_id.clone(),
                emoji: emoji.clone(),
                action: reverse,
            }));
        }
    }
}

/// The send may or may not have reached the server: keep the action and try again later.
fn outcome_open(error: &CoreSdkError) -> bool {
    matches!(
        error.code(),
        Some(
            ErrorCode::ConnectionFailed
                | ErrorCode::ConnectionClosed
                | ErrorCode::ConnectionTimeout
                | ErrorCode::OperationTimeout
                | ErrorCode::NetworkTimeout
        )
    )
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl MessageActionQueuePort for MessageActionQueue {
    async fn submit(&self, action: MessageTransportAction) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut pending = self.load().await?;
        if !queue_pending_action(&mut pending, action.clone()) {
            return self.save(&pending).await;
        }
        self.save(&pending).await?;
        self.flush(&mut pending, Some(&action)).await
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/reliable_queue/actions/tests.rs"]
mod tests;
