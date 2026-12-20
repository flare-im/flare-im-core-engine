pub(crate) mod event_application;

pub(crate) mod incoming_message_converger;
pub(crate) mod local_identity_repair;
pub(crate) mod message_deduper;
use std::sync::Arc;

use crate::Result;
use crate::application::InboundSource;
use crate::application::commands::ConversationProjectionApplier;
use crate::application::commands::IncomingMessageConverger;
use crate::application::commands::notification::partition_notification_durability;
use crate::domain::IMMessage;
use crate::domain::MessageStore;
use crate::domain::ReliableSendQueuePort;
use crate::domain::transaction::StorePorts;
use crate::events::EventBus;

pub(crate) struct InboundBatch {
    pub(crate) durable: Vec<IMMessage>,
    ephemeral: Vec<IMMessage>,
}

impl InboundBatch {
    pub(crate) fn from_messages(messages: Vec<IMMessage>) -> Self {
        let (durable, ephemeral) = partition_notification_durability(messages);
        Self { durable, ephemeral }
    }

    pub(crate) fn into_notifications(mut self) -> Vec<IMMessage> {
        self.durable.append(&mut self.ephemeral);
        self.durable
    }

    pub(crate) fn into_ephemeral(self) -> Vec<IMMessage> {
        self.ephemeral
    }

    pub(crate) fn len(&self) -> usize {
        self.durable.len() + self.ephemeral.len()
    }

    pub(crate) fn append(&mut self, mut next: Self) {
        self.durable.append(&mut next.durable);
        self.ephemeral.append(&mut next.ephemeral);
    }
}

/// Both socket delivery and replay stage the canonical rows and latest previews, then
/// commit unread changes with their projection receipt. Cursor evidence follows this call.
pub(crate) struct ApplyInbound {
    bus: EventBus,
    messages: Arc<dyn MessageStore>,
    converger: IncomingMessageConverger,
    projection: ConversationProjectionApplier,
}

impl ApplyInbound {
    pub(crate) fn new(
        make_ack: fn(&IMMessage) -> crate::domain::message::model::SendAck,
        stores: &StorePorts,
        bus: &EventBus,
        queue: Option<Arc<dyn ReliableSendQueuePort>>,
    ) -> Self {
        Self {
            bus: bus.clone(),
            messages: stores.messages.clone(),
            converger: IncomingMessageConverger::new(
                make_ack,
                stores.messages.clone(),
                stores.conversations.clone(),
                bus.clone(),
                queue,
            )
            .with_cursors(stores.cursors.clone()),
            projection: ConversationProjectionApplier::new(stores.clone(), bus.clone()),
        }
    }

    pub(crate) fn set_reliable_queue(&self, queue: Option<Arc<dyn ReliableSendQueuePort>>) {
        self.converger.set_reliable_queue(queue);
    }

    pub(crate) async fn prepare(
        &self,
        user_id: &str,
        messages: Vec<IMMessage>,
        source: InboundSource,
    ) -> Result<InboundBatch> {
        let rows = self
            .converger
            .converge_messages(user_id, messages, source)
            .await?;
        Ok(InboundBatch::from_messages(rows))
    }

    pub(crate) async fn persist(
        &self,
        messages: &[IMMessage],
        user_id: &str,
        mode: InboundSource,
    ) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        self.messages.save_batch(messages).await?;
        self.projection
            .apply_messages_with_mode(messages, user_id, mode)
            .await?;
        self.bus.notify_committed(messages);
        Ok(())
    }
}

/// Core-only receive: no profile provider, no business extension, no plugins. Single chat, group,
/// quote and forward land through the one inbound path with the same unread rules.
#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/message/inbound/mod/core_only_tests.rs"]
mod core_only_tests;
