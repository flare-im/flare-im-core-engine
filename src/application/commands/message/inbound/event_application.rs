//! Apply the same message events from realtime delivery and synchronization replay.

use flare_im_core_protocol::common::{
    Event, MessageDeleteEvent, MessageEditEvent, MessageRecallEvent, ReadReceiptEvent,
    event::Payload,
};

use crate::domain::message::model::MessageStatus;
use crate::domain::sync::port::SyncRecordCodec;
use crate::domain::transaction::StorePorts;
use crate::domain::{
    DELETE_SCOPE_CONVERSATION_GLOBAL, EditApplyResult, IMMessage, MessageStore,
    OperationApplyResult, SyncPolicy, message_media_file_ids,
};
use crate::error::Result;
use crate::events::MessageEvent;

// The applied event is moved directly to the bus without an extra allocation.
#[allow(clippy::large_enum_variant)]
pub(crate) enum MessageEventApplication {
    Applied(MessageEvent),
    Unchanged,
    Observed,
    Missing,
    Invalid,
    Other,
}

pub(crate) struct MessageEventApplier<'a> {
    stores: Option<&'a StorePorts>,
    user_id: &'a str,
    conversation_id: &'a str,
    sequence: Option<u64>,
    codec: SyncRecordCodec,
}

impl<'a> MessageEventApplier<'a> {
    pub(crate) fn new(
        stores: Option<&'a StorePorts>,
        user_id: &'a str,
        conversation_id: &'a str,
        event: &Event,
        codec: SyncRecordCodec,
    ) -> Self {
        Self {
            stores,
            user_id,
            conversation_id,
            sequence: (event.conversation_seq > 0).then_some(event.conversation_seq),
            codec,
        }
    }

    pub(crate) async fn apply(&self, event: &Event) -> Result<MessageEventApplication> {
        use MessageEventApplication::*;
        let conversation_id = || self.conversation_id.to_owned();
        let outcome = match event.payload.as_ref() {
            Some(Payload::Recall(recall)) => return self.recall(recall).await,
            Some(Payload::Edit(edit)) => return self.edit(edit).await,
            Some(Payload::Delete(delete)) => return self.delete(delete).await,
            Some(Payload::Read(read)) => return self.read(read).await,
            Some(Payload::Reaction(reaction)) => {
                let result = match self.messages() {
                    Some(messages) => {
                        messages
                            .apply_reaction_event(
                                self.conversation_id,
                                &reaction.server_msg_id,
                                &reaction.user_id,
                                &reaction.emoji,
                                reaction.action,
                                self.sequence,
                            )
                            .await?
                    }
                    None => OperationApplyResult::Applied,
                };
                result.into_application(|| MessageEvent::ReactionChanged {
                    conversation_id: conversation_id(),
                    server_msg_id: reaction.server_msg_id.clone(),
                    user_id: reaction.user_id.clone(),
                    emoji: reaction.emoji.clone(),
                    action: reaction.action,
                })
            }
            Some(Payload::PluginState(state)) => {
                use crate::application::commands::{
                    PluginSharedStateOutcome, apply_plugin_shared_state,
                };
                let Some(messages) = self.messages() else {
                    return Ok(Missing);
                };
                match apply_plugin_shared_state(messages, state).await? {
                    PluginSharedStateOutcome::Applied {
                        conversation_id: stored_id,
                        message_id,
                        version,
                    } => Applied(MessageEvent::PluginStateChanged {
                        conversation_id: if self.conversation_id.is_empty() {
                            stored_id
                        } else {
                            conversation_id()
                        },
                        message_id,
                        version,
                    }),
                    PluginSharedStateOutcome::Ignored | PluginSharedStateOutcome::Rejected => {
                        Observed
                    }
                    PluginSharedStateOutcome::NotFound => Missing,
                }
            }
            Some(Payload::Custom(custom)) => Applied(MessageEvent::Custom {
                conversation_id: conversation_id(),
                event: custom.clone(),
            }),
            Some(payload) => return self.apply_message_state(payload).await,
            None => Other,
        };
        Ok(outcome)
    }

    fn messages(&self) -> Option<&dyn MessageStore> {
        self.stores.map(|stores| stores.messages.as_ref())
    }

    /// Revocation reaches the media cache through sync: a recalled or deleted message's files
    /// leave this device. Best effort; the message itself is already gone from the timeline.
    async fn drop_cached_media(&self, message: &IMMessage) {
        let (Some(cache), Some(content)) = (
            self.stores
                .and_then(|stores| stores.media_cache_invalidation.as_ref()),
            message.content.as_ref(),
        ) else {
            return;
        };
        for file_id in message_media_file_ids(content) {
            if let Err(error) = cache.invalidate(file_id).await {
                tracing::warn!(%error, file_id, "dropping a revoked message's cached media failed");
            }
        }
    }

    /// A recalled message that counted as unread leaves the conversation's unread count (and the
    /// badge, which the notification center recomputes on the recall). Best effort: the next
    /// summary sync carries the server's count, which drops it the same way.
    async fn withdraw_unread(&self, message: &IMMessage) {
        let Some(stores) = self.stores else {
            return;
        };
        for _ in 0..3 {
            let previous = match stores.conversations.get(&message.conversation_id).await {
                Ok(Some(conversation)) => conversation,
                Ok(None) => return,
                Err(error) => {
                    tracing::warn!(%error, "reading the conversation of a recalled message failed");
                    return;
                }
            };
            let mut projected = previous.clone();
            if !crate::domain::withdraw_recalled_unread(&mut projected, message, self.user_id) {
                return;
            }
            match stores
                .conversations
                .commit_message_projection(&previous, &projected)
                .await
            {
                Ok(true) => return,
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!(%error, "withdrawing a recalled message from the unread count failed");
                    return;
                }
            }
        }
    }

    async fn recall(&self, recall: &MessageRecallEvent) -> Result<MessageEventApplication> {
        let mut conversation_id = self.conversation_id.to_owned();
        if let Some(messages) = self.messages() {
            let stored = stored_message(messages, &recall.server_msg_id).await;
            if messages
                .update_status(&recall.server_msg_id, MessageStatus::Recalled)
                .await?
                == 0
            {
                return Ok(MessageEventApplication::Missing);
            }
            if let Some(message) = stored {
                if conversation_id.is_empty() {
                    conversation_id = message.conversation_id.clone();
                }
                self.withdraw_unread(&message).await;
                self.drop_cached_media(&message).await;
            }
        }
        Ok(MessageEventApplication::Applied(MessageEvent::Recalled {
            conversation_id,
            event: recall.clone(),
        }))
    }

    async fn edit(&self, edit: &MessageEditEvent) -> Result<MessageEventApplication> {
        use MessageEventApplication::*;
        let Some(content) = edit.new_content.as_ref() else {
            return Ok(Invalid);
        };
        if let Some(messages) = self.messages() {
            if let Some(stored) = messages.get(&edit.server_msg_id).await?
                && !crate::domain::inbound_edit_allowed(&stored, content)
            {
                return Ok(Unchanged);
            }
            match messages
                .apply_edit_event(
                    &edit.server_msg_id,
                    (self.codec.message_content)(content),
                    self.sequence,
                )
                .await?
            {
                EditApplyResult::IgnoredStale => return Ok(Unchanged),
                EditApplyResult::NotFound => return Ok(Missing),
                EditApplyResult::Applied => {}
            }
        }
        Ok(Applied(MessageEvent::Edited {
            conversation_id: self.conversation_id.to_owned(),
            server_msg_id: edit.server_msg_id.clone(),
        }))
    }

    async fn delete(&self, delete: &MessageDeleteEvent) -> Result<MessageEventApplication> {
        if !SyncPolicy::evaluate_delete_visibility(
            self.user_id,
            delete.scope.unwrap_or(1),
            delete.target_user_id.as_deref(),
        )
        .apply_to_current_user
        {
            return Ok(MessageEventApplication::Observed);
        }
        let result = match self.messages() {
            Some(messages) => {
                let stored = stored_message(messages, &delete.server_msg_id).await;
                let result = messages
                    .apply_delete_event(&delete.server_msg_id, self.sequence)
                    .await?;
                if delete.scope == Some(DELETE_SCOPE_CONVERSATION_GLOBAL)
                    && let (OperationApplyResult::Applied, Some(message)) = (&result, stored)
                {
                    self.drop_cached_media(&message).await;
                }
                result
            }
            None => OperationApplyResult::Applied,
        };
        Ok(result.into_application(|| MessageEvent::Deleted {
            conversation_id: self.conversation_id.to_owned(),
            event: delete.clone(),
        }))
    }

    async fn read(&self, read: &ReadReceiptEvent) -> Result<MessageEventApplication> {
        if let Some(stores) = self.stores
            && read.read_seq > 0
            && !self.user_id.is_empty()
            && !read.user_id.is_empty()
        {
            if read.user_id == self.user_id {
                crate::application::commands::sync::SyncApplyUseCase::apply_remote_read(
                    stores,
                    self.user_id,
                    self.conversation_id,
                    read.read_seq,
                    None,
                )
                .await?;
            } else {
                stores
                    .messages
                    .mark_outgoing_read_upto_seq(self.conversation_id, self.user_id, read.read_seq)
                    .await?;
            }
        }
        Ok(MessageEventApplication::Applied(
            MessageEvent::ReadReceipt {
                conversation_id: self.conversation_id.to_owned(),
                event: read.clone(),
            },
        ))
    }

    async fn apply_message_state(&self, payload: &Payload) -> Result<MessageEventApplication> {
        use MessageEventApplication::*;
        let conversation_id = || self.conversation_id.to_owned();
        let outcome = match payload {
            Payload::RetentionScheduled(event) => {
                let (Some(policy), Some(state)) = (&event.policy, &event.state) else {
                    return Ok(Invalid);
                };
                let result = match self.messages() {
                    Some(messages) => {
                        messages
                            .apply_retention_scheduled_event(
                                &event.server_msg_id,
                                policy,
                                state,
                                event.scheduled_at,
                                self.sequence,
                            )
                            .await?
                    }
                    None => OperationApplyResult::Applied,
                };
                result.into_application(|| MessageEvent::RetentionScheduled {
                    conversation_id: conversation_id(),
                    event: event.clone(),
                })
            }
            Payload::RetentionExpired(event) => {
                let Some(state) = &event.state else {
                    return Ok(Invalid);
                };
                let result = match self.messages() {
                    Some(messages) => {
                        messages
                            .apply_retention_expired_event(
                                &event.server_msg_id,
                                state,
                                event.expired_at,
                                self.sequence,
                            )
                            .await?
                    }
                    None => OperationApplyResult::Applied,
                };
                result.into_application(|| MessageEvent::RetentionExpired {
                    conversation_id: conversation_id(),
                    event: event.clone(),
                })
            }
            Payload::RetentionPurged(event) => {
                let Some(state) = &event.state else {
                    return Ok(Invalid);
                };
                let result = match self.messages() {
                    Some(messages) => {
                        messages
                            .apply_retention_purged_event(
                                &event.server_msg_id,
                                state,
                                event.purged_at,
                                self.sequence,
                            )
                            .await?
                    }
                    None => OperationApplyResult::Applied,
                };
                result.into_application(|| MessageEvent::RetentionPurged {
                    conversation_id: conversation_id(),
                    event: event.clone(),
                })
            }
            Payload::Pin(pin) => {
                if !self.pin_visible(pin.scope, &pin.pinned_by) {
                    return Ok(Observed);
                }
                self.set_pin(&pin.server_msg_id, true)
                    .await?
                    .into_application(|| MessageEvent::Pinned {
                        conversation_id: conversation_id(),
                        event: pin.clone(),
                    })
            }
            Payload::Unpin(unpin) => {
                if !self.pin_visible(unpin.scope, &unpin.unpinned_by) {
                    return Ok(Observed);
                }
                self.set_pin(&unpin.server_msg_id, false)
                    .await?
                    .into_application(|| MessageEvent::Unpinned {
                        conversation_id: conversation_id(),
                        event: unpin.clone(),
                    })
            }
            Payload::Mark(mark) => {
                let color = (!mark.color.trim().is_empty()).then_some(mark.color.as_str());
                self.set_mark(&mark.server_msg_id, mark.mark_type, color, true)
                    .await?
                    .into_application(|| MessageEvent::Marked {
                        conversation_id: conversation_id(),
                        event: mark.clone(),
                    })
            }
            Payload::Unmark(unmark) => self
                .set_mark(&unmark.server_msg_id, unmark.mark_type, None, false)
                .await?
                .into_application(|| MessageEvent::Unmarked {
                    conversation_id: conversation_id(),
                    event: unmark.clone(),
                }),
            _ => Other,
        };
        Ok(outcome)
    }

    fn pin_visible(&self, scope: i32, actor: &str) -> bool {
        scope == 0 || (scope == 1 && !self.user_id.is_empty() && actor == self.user_id)
    }

    async fn set_pin(&self, id: &str, enabled: bool) -> Result<OperationApplyResult> {
        match self.messages() {
            Some(messages) => messages.apply_pin_event(id, enabled, self.sequence).await,
            None => Ok(OperationApplyResult::Applied),
        }
    }

    async fn set_mark(
        &self,
        id: &str,
        kind: i32,
        color: Option<&str>,
        enabled: bool,
    ) -> Result<OperationApplyResult> {
        match self.messages() {
            Some(messages) => {
                messages
                    .apply_mark_event(id, kind, color, enabled, self.sequence)
                    .await
            }
            None => Ok(OperationApplyResult::Applied),
        }
    }
}

/// The row a recall or delete is about to change, read first for its media; a failed read only
/// skips the cache cleanup.
async fn stored_message(messages: &dyn MessageStore, message_id: &str) -> Option<IMMessage> {
    messages
        .get(message_id)
        .await
        .inspect_err(|error| tracing::warn!(%error, "revoked message lookup failed"))
        .ok()
        .flatten()
}

trait MessageOperationResult {
    fn into_application(self, event: impl FnOnce() -> MessageEvent) -> MessageEventApplication;
}

impl MessageOperationResult for OperationApplyResult {
    fn into_application(self, event: impl FnOnce() -> MessageEvent) -> MessageEventApplication {
        match self {
            Self::Applied => MessageEventApplication::Applied(event()),
            Self::IgnoredStale => MessageEventApplication::Unchanged,
            Self::NotFound => MessageEventApplication::Missing,
        }
    }
}
