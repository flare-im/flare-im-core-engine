use flare_im_core_protocol::common::event::Payload as DomainEventPayload;

use crate::application::commands::{EventClaim, EventDeduper};
use crate::domain::sync::port::SyncRecordCodec;
use crate::domain::transaction::StorePorts;
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{ConversationEvent, EventBus, ExtensionEvent, MessageEvent, SdkEvent};

use crate::application::commands::sync::apply::models::ReplayMode;

use crate::application::commands::message::inbound::event_application::{
    MessageEventApplication, MessageEventApplier,
};

pub(crate) struct SyncEventApplier {
    codec: SyncRecordCodec,
    stores: StorePorts,
    bus: EventBus,
    event_deduper: EventDeduper,
}

impl SyncEventApplier {
    pub(crate) fn new(
        codec: SyncRecordCodec,
        stores: StorePorts,
        bus: EventBus,
        event_deduper: EventDeduper,
    ) -> Self {
        Self {
            codec,
            stores,
            bus,
            event_deduper,
        }
    }

    /// 逐条应用事件，返回与入参**一一对齐**的应用结果（true=已应用或已覆盖，可计入游标；
    /// false=目标暂不可用/应用失败，必须留在游标之外等待重放——游标越过它就等于永久丢弃）。
    pub(crate) async fn apply_events(
        &self,
        user_id: &str,
        events: &[flare_im_core_protocol::common::Event],
        mode: ReplayMode,
    ) -> Vec<bool> {
        let mut outcomes = Vec::with_capacity(events.len());
        for event in events {
            let reservation = match self.event_deduper.claim(event) {
                EventClaim::Applied => {
                    outcomes.push(true);
                    continue;
                }
                EventClaim::InFlight => {
                    outcomes.push(false);
                    continue;
                }
                EventClaim::New(reservation) => reservation,
            };
            match self.apply_event(user_id, event, mode).await {
                Ok(true) => {
                    reservation.complete();
                    outcomes.push(true);
                }
                Ok(false) => {
                    outcomes.push(false);
                    tracing::warn!(
                        conversation_id = %event.conversation_id,
                        seq = event.conversation_seq,
                        event_type = event.r#type,
                        "关键事件目标状态暂不可用，保留后续重放机会"
                    );
                }
                Err(error) => {
                    outcomes.push(false);
                    tracing::warn!(
                        conversation_id = %event.conversation_id,
                        seq = event.conversation_seq,
                        event_type = event.r#type,
                        error = %error,
                        "关键事件应用失败，保留后续重放机会"
                    );
                }
            }
        }
        outcomes
    }

    async fn apply_event(
        &self,
        user_id: &str,
        event: &flare_im_core_protocol::common::Event,
        mode: ReplayMode,
    ) -> Result<bool> {
        use MessageEventApplication::*;
        let applier = MessageEventApplier::new(
            Some(&self.stores),
            user_id,
            event.conversation_id.trim(),
            event,
            self.codec,
        );
        let is_delete = matches!(&event.payload, Some(DomainEventPayload::Delete(_)));
        match applier.apply(event).await? {
            Applied(message) => self.publish_message_event(message, mode),
            Unchanged => return Ok(true),
            Missing => return self.missing_target_is_already_covered(user_id, event).await,
            Invalid => return Ok(false),
            Observed => {}
            Other => self.apply_conversation_event(event).await?,
        }
        self.publish_extension_if_needed(event, mode, is_delete);
        Ok(true)
    }

    fn publish_message_event(&self, message: MessageEvent, mode: ReplayMode) {
        if let MessageEvent::Recalled {
            conversation_id, ..
        } = &message
            && matches!(mode, ReplayMode::CriticalEvents)
        {
            // Refresh the cached preview without firing a live recall callback on replay.
            self.bus
                .emit(SdkEvent::Conversation(ConversationEvent::Updated {
                    conversation_id: conversation_id.clone(),
                }));
            return;
        }
        let deleted = match &message {
            MessageEvent::Deleted { event, .. }
                if matches!(mode, ReplayMode::SingleConversation) =>
            {
                Some((self.codec.message_delete)(event))
            }
            _ => None,
        };
        self.bus.emit(SdkEvent::Message(message));
        if let Some(payload) = deleted {
            self.bus.emit(SdkEvent::Extension(ExtensionEvent {
                source: "sync_replay".to_string(),
                event_type: "message_delete".to_string(),
                payload,
            }));
        }
    }

    async fn apply_conversation_event(
        &self,
        event: &flare_im_core_protocol::common::Event,
    ) -> Result<()> {
        let conversation_id = event.conversation_id.clone();
        match event.payload.as_ref() {
            Some(DomainEventPayload::ConversationDelete(_)) => {
                self.stores.conversations.delete(&conversation_id).await?;
                self.bus
                    .emit(SdkEvent::Conversation(ConversationEvent::Deleted {
                        conversation_id,
                    }));
            }
            Some(DomainEventPayload::Conversation(_)) => {
                self.bus
                    .emit(SdkEvent::Conversation(ConversationEvent::Updated {
                        conversation_id,
                    }));
            }
            _ => {}
        }
        Ok(())
    }

    async fn missing_target_is_already_covered(
        &self,
        user_id: &str,
        event: &flare_im_core_protocol::common::Event,
    ) -> Result<bool> {
        if user_id.is_empty()
            || event.conversation_id.trim().is_empty()
            || event.conversation_seq == 0
        {
            return Ok(false);
        }

        // The event seq is an upper bound on its target seq. A visibility floor
        // at or beyond it hides the target even when the payload only carries its ID.
        let cleared_floor = self
            .stores
            .conversations
            .get(&event.conversation_id)
            .await?
            .map(|conversation| crate::domain::sync_visibility_floor(&conversation))
            .unwrap_or_default();
        Ok(cleared_floor >= event.conversation_seq)
    }

    fn publish_extension_if_needed(
        &self,
        event: &flare_im_core_protocol::common::Event,
        mode: ReplayMode,
        is_delete: bool,
    ) {
        match mode {
            ReplayMode::SingleConversation => {
                if is_delete {
                    return;
                }
                match event.r#type {
                    11..=15 | 99 => {
                        self.bus.emit(SdkEvent::Extension(ExtensionEvent {
                            source: "sync_replay".to_string(),
                            event_type: format!("event_type_{}", event.r#type),
                            payload: (self.codec.event)(event),
                        }));
                    }
                    _ => {}
                }
            }
            ReplayMode::CriticalEvents => {
                self.bus.emit(SdkEvent::Extension(ExtensionEvent {
                    source: "sync_query_events".to_string(),
                    event_type: format!("event_type_{}", event.r#type),
                    payload: (self.codec.event)(event),
                }));
            }
        }
    }
}

#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/application/commands/sync/apply/event_applier/tests.rs"]
mod tests;
