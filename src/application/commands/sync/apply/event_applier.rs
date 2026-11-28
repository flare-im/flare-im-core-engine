use flare_proto::common::{MessageStatus, event::Payload as DomainEventPayload};
use prost::Message;

use crate::application::commands::{EventClaim, EventDeduper};
use crate::domain::transaction::StorePorts;
use crate::domain::{EditApplyResult, OperationApplyResult, SyncPolicy, local_cleared_through_seq};
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{ConversationEvent, EventBus, ExtensionEvent, MessageEvent, SdkEvent};

use crate::application::commands::sync::apply::models::ReplayMode;

const MESSAGE_PIN_SCOPE_CONVERSATION: i32 = 0;
const MESSAGE_PIN_SCOPE_SELF: i32 = 1;

fn message_pin_visible_to_user(scope: i32, actor_user_id: &str, current_user_id: &str) -> bool {
    scope == MESSAGE_PIN_SCOPE_CONVERSATION
        || (scope == MESSAGE_PIN_SCOPE_SELF && actor_user_id == current_user_id)
}

pub(crate) struct SyncEventApplier {
    stores: StorePorts,
    bus: EventBus,
    event_deduper: EventDeduper,
}

impl SyncEventApplier {
    pub(crate) fn new(stores: StorePorts, bus: EventBus, event_deduper: EventDeduper) -> Self {
        Self {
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
        events: &[flare_proto::common::Event],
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
        event: &flare_proto::common::Event,
        mode: ReplayMode,
    ) -> Result<bool> {
        if let Some(DomainEventPayload::Recall(recall)) = &event.payload {
            let Some(_) = self.stores.messages.get(&recall.server_msg_id).await? else {
                return self.missing_target_is_already_covered(user_id, event).await;
            };
            self.stores
                .messages
                .update_status(&recall.server_msg_id, MessageStatus::Recalled as i32)
                .await?;
            if matches!(mode, ReplayMode::SingleConversation) {
                self.bus.emit(SdkEvent::Message(MessageEvent::Recalled {
                    conversation_id: event.conversation_id.clone(),
                    event: recall.clone(),
                }));
            }
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Edit(edit)) = &event.payload {
            let Some(new_content) = edit.new_content.as_ref() else {
                tracing::warn!(
                    server_msg_id = %edit.server_msg_id,
                    "sync edit event missing new_content; keeping event replayable"
                );
                return Ok(false);
            };
            // Core never edits a plugin card nor turns a message into one; applied, such an
            // event would forge or erase a card. Consumed without effect (a replay decides
            // the same).
            if let Some(stored) = self.stores.messages.get(&edit.server_msg_id).await?
                && !crate::domain::inbound_edit_allowed(&stored, new_content)
            {
                tracing::warn!(
                    server_msg_id = %edit.server_msg_id,
                    "sync edit event touches a plugin card; ignored"
                );
                return Ok(true);
            }
            match self
                .stores
                .messages
                .apply_edit_event(
                    &edit.server_msg_id,
                    new_content.encode_to_vec(),
                    operation_seq(event),
                )
                .await
            {
                Ok(EditApplyResult::IgnoredStale) => {
                    return Ok(true);
                }
                Ok(EditApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(EditApplyResult::Applied) => {}
                Err(error) => return Err(error),
            }
            self.bus.emit(SdkEvent::Message(MessageEvent::Edited {
                conversation_id: event.conversation_id.clone(),
                server_msg_id: edit.server_msg_id.clone(),
            }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Reaction(reaction)) = &event.payload {
            let applied = self
                .stores
                .messages
                .apply_reaction_event(
                    &event.conversation_id,
                    &reaction.server_msg_id,
                    &reaction.user_id,
                    &reaction.emoji,
                    reaction.action,
                    operation_seq(event),
                )
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus
                .emit(SdkEvent::Message(MessageEvent::ReactionChanged {
                    conversation_id: event.conversation_id.clone(),
                    server_msg_id: reaction.server_msg_id.clone(),
                    user_id: reaction.user_id.clone(),
                    emoji: reaction.emoji.clone(),
                    action: reaction.action,
                }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Delete(delete)) = &event.payload {
            let operation_seq = operation_seq(event);
            if SyncPolicy::evaluate_delete_visibility(
                user_id,
                delete.scope.unwrap_or(1),
                delete.target_user_id.as_deref(),
            )
            .apply_to_current_user
            {
                match self
                    .stores
                    .messages
                    .apply_delete_event(&delete.server_msg_id, operation_seq)
                    .await
                {
                    Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                    Ok(OperationApplyResult::NotFound) => {
                        return self.missing_target_is_already_covered(user_id, event).await;
                    }
                    Ok(OperationApplyResult::Applied) => {}
                    Err(error) => return Err(error),
                }
                self.bus.emit(SdkEvent::Message(MessageEvent::Deleted {
                    conversation_id: event.conversation_id.clone(),
                    event: delete.clone(),
                }));
                if matches!(mode, ReplayMode::SingleConversation) {
                    self.bus.emit(SdkEvent::Extension(ExtensionEvent {
                        source: "sync_replay".to_string(),
                        event_type: "message_delete".to_string(),
                        payload: delete.encode_to_vec(),
                    }));
                }
            }
            self.publish_extension_if_needed(event, mode, true);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Read(read)) = &event.payload {
            if !user_id.is_empty() && read.user_id == user_id && read.read_seq > 0 {
                crate::application::commands::sync::SyncApplyUseCase::apply_remote_read(
                    &self.stores,
                    user_id,
                    &event.conversation_id,
                    read.read_seq,
                    None,
                )
                .await?;
            }
            if !user_id.is_empty()
                && !read.user_id.is_empty()
                && read.user_id != user_id
                && read.read_seq > 0
            {
                self.stores
                    .messages
                    .mark_outgoing_read_upto_seq(&event.conversation_id, user_id, read.read_seq)
                    .await?;
            }
            self.bus.emit(SdkEvent::Message(MessageEvent::ReadReceipt {
                conversation_id: event.conversation_id.clone(),
                event: read.clone(),
            }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::RetentionScheduled(retention_scheduled)) = &event.payload {
            let (Some(policy), Some(state)) = (
                retention_scheduled.policy.as_ref(),
                retention_scheduled.state.as_ref(),
            ) else {
                tracing::warn!(
                    server_msg_id = %retention_scheduled.server_msg_id,
                    "sync retention scheduled event missing policy/state; keeping event replayable"
                );
                return Ok(false);
            };
            let applied = self
                .stores
                .messages
                .apply_retention_scheduled_event(
                    &retention_scheduled.server_msg_id,
                    policy,
                    state,
                    retention_scheduled.scheduled_at,
                    operation_seq(event),
                )
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus
                .emit(SdkEvent::Message(MessageEvent::RetentionScheduled {
                    conversation_id: event.conversation_id.clone(),
                    event: retention_scheduled.clone(),
                }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::RetentionExpired(retention_expired)) = &event.payload {
            let Some(state) = retention_expired.state.as_ref() else {
                tracing::warn!(
                    server_msg_id = %retention_expired.server_msg_id,
                    "sync retention expired event missing state; keeping event replayable"
                );
                return Ok(false);
            };
            let applied = self
                .stores
                .messages
                .apply_retention_expired_event(
                    &retention_expired.server_msg_id,
                    state,
                    retention_expired.expired_at,
                    operation_seq(event),
                )
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus
                .emit(SdkEvent::Message(MessageEvent::RetentionExpired {
                    conversation_id: event.conversation_id.clone(),
                    event: retention_expired.clone(),
                }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::RetentionPurged(retention_purged)) = &event.payload {
            let Some(state) = retention_purged.state.as_ref() else {
                tracing::warn!(
                    server_msg_id = %retention_purged.server_msg_id,
                    "sync retention purged event missing state; keeping event replayable"
                );
                return Ok(false);
            };
            let applied = self
                .stores
                .messages
                .apply_retention_purged_event(
                    &retention_purged.server_msg_id,
                    state,
                    retention_purged.purged_at,
                    operation_seq(event),
                )
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus
                .emit(SdkEvent::Message(MessageEvent::RetentionPurged {
                    conversation_id: event.conversation_id.clone(),
                    event: retention_purged.clone(),
                }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Pin(pin)) = &event.payload {
            if !message_pin_visible_to_user(pin.scope, &pin.pinned_by, user_id) {
                self.publish_extension_if_needed(event, mode, false);
                return Ok(true);
            }
            let applied = self
                .stores
                .messages
                .apply_pin_event(&pin.server_msg_id, true, operation_seq(event))
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus.emit(SdkEvent::Message(MessageEvent::Pinned {
                conversation_id: event.conversation_id.clone(),
                event: pin.clone(),
            }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Unpin(unpin)) = &event.payload {
            if !message_pin_visible_to_user(unpin.scope, &unpin.unpinned_by, user_id) {
                self.publish_extension_if_needed(event, mode, false);
                return Ok(true);
            }
            let applied = self
                .stores
                .messages
                .apply_pin_event(&unpin.server_msg_id, false, operation_seq(event))
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus.emit(SdkEvent::Message(MessageEvent::Unpinned {
                conversation_id: event.conversation_id.clone(),
                event: unpin.clone(),
            }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Mark(mark)) = &event.payload {
            let applied = self
                .stores
                .messages
                .apply_mark_event(
                    &mark.server_msg_id,
                    mark.mark_type,
                    if mark.color.trim().is_empty() {
                        None
                    } else {
                        Some(mark.color.as_str())
                    },
                    true,
                    operation_seq(event),
                )
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus.emit(SdkEvent::Message(MessageEvent::Marked {
                conversation_id: event.conversation_id.clone(),
                event: mark.clone(),
            }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Unmark(unmark)) = &event.payload {
            let applied = self
                .stores
                .messages
                .apply_mark_event(
                    &unmark.server_msg_id,
                    unmark.mark_type,
                    None,
                    false,
                    operation_seq(event),
                )
                .await;
            if matches!(applied, Ok(OperationApplyResult::IgnoredStale)) {
                return Ok(true);
            }
            match applied {
                Ok(OperationApplyResult::Applied) => {}
                Ok(OperationApplyResult::NotFound) => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
                Ok(OperationApplyResult::IgnoredStale) => return Ok(true),
                Err(error) => return Err(error),
            }
            self.bus.emit(SdkEvent::Message(MessageEvent::Unmarked {
                conversation_id: event.conversation_id.clone(),
                event: unmark.clone(),
            }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::PluginState(plugin_state)) = &event.payload {
            use crate::application::commands::{
                PluginSharedStateOutcome, apply_plugin_shared_state,
            };
            match apply_plugin_shared_state(self.stores.messages.as_ref(), plugin_state).await? {
                PluginSharedStateOutcome::Applied {
                    conversation_id,
                    message_id,
                    version,
                } => {
                    self.bus
                        .emit(SdkEvent::Message(MessageEvent::PluginStateChanged {
                            conversation_id: if event.conversation_id.trim().is_empty() {
                                conversation_id
                            } else {
                                event.conversation_id.clone()
                            },
                            message_id,
                            version,
                        }));
                }
                PluginSharedStateOutcome::Ignored | PluginSharedStateOutcome::Rejected => {}
                PluginSharedStateOutcome::NotFound => {
                    return self.missing_target_is_already_covered(user_id, event).await;
                }
            }
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Custom(custom)) = &event.payload {
            self.bus.emit(SdkEvent::Message(MessageEvent::Custom {
                conversation_id: event.conversation_id.clone(),
                event: custom.clone(),
            }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::ConversationDelete(_)) = &event.payload {
            if let Err(error) = self
                .stores
                .conversations
                .delete(&event.conversation_id)
                .await
            {
                tracing::warn!(
                    conversation_id = %event.conversation_id,
                    error = %error,
                    "ConversationDelete: local conversation purge failed"
                );
            }
            self.bus
                .emit(SdkEvent::Conversation(ConversationEvent::Deleted {
                    conversation_id: event.conversation_id.clone(),
                }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        if let Some(DomainEventPayload::Conversation(_)) = &event.payload {
            self.bus
                .emit(SdkEvent::Conversation(ConversationEvent::Updated {
                    conversation_id: event.conversation_id.clone(),
                }));
            self.publish_extension_if_needed(event, mode, false);
            return Ok(true);
        }
        self.publish_extension_if_needed(event, mode, false);
        Ok(true)
    }

    async fn missing_target_is_already_covered(
        &self,
        user_id: &str,
        event: &flare_proto::common::Event,
    ) -> Result<bool> {
        let target_seq = if event.conversation_seq > 0 {
            event.conversation_seq
        } else {
            0
        };
        if user_id.is_empty() || event.conversation_id.trim().is_empty() || target_seq == 0 {
            return Ok(false);
        }
        let message_cursor = self
            .stores
            .cursors
            .get_conversation_cursor(user_id, &event.conversation_id)
            .await?
            .map(|cursor| cursor.last_seq)
            .unwrap_or_default();
        if message_cursor >= target_seq {
            return Ok(true);
        }

        let local_max_seq = self
            .stores
            .conversations
            .get_local_max_seq(&event.conversation_id)
            .await?;
        if local_max_seq >= target_seq {
            return Ok(true);
        }

        let cleared_floor = self
            .stores
            .conversations
            .get(&event.conversation_id)
            .await?
            .map(|conversation| crate::domain::sync_visibility_floor(&conversation))
            .unwrap_or_default();
        Ok(cleared_floor >= target_seq)
    }

    fn publish_extension_if_needed(
        &self,
        event: &flare_proto::common::Event,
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
                            payload: event.encode_to_vec(),
                        }));
                    }
                    _ => {}
                }
            }
            ReplayMode::CriticalEvents => {
                self.bus.emit(SdkEvent::Extension(ExtensionEvent {
                    source: "sync_query_events".to_string(),
                    event_type: format!("event_type_{}", event.r#type),
                    payload: event.encode_to_vec(),
                }));
            }
        }
    }
}

#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/application/commands/sync/apply/event_applier/tests.rs"]
mod tests;

fn operation_seq(event: &flare_proto::common::Event) -> Option<u64> {
    (event.conversation_seq > 0).then_some(event.conversation_seq)
}
