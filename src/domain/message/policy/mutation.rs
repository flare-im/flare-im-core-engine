use crate::domain::message::model::{MarkType, ReactionAction};
use crate::domain::{MessageActor, MessageTransportAction, ResolvedMessage};
use crate::error::{CoreSdkError, ErrorCode, Result};

pub(crate) const DELETE_TYPE_SOFT: i32 = 1;
pub(crate) const DELETE_SCOPE_USER_PRIVATE: i32 = 1;
pub(crate) const DELETE_SCOPE_CONVERSATION_GLOBAL: i32 = 2;
pub(crate) const MESSAGE_PIN_SCOPE_CONVERSATION: i32 = 0;
pub(crate) const MESSAGE_PIN_SCOPE_SELF: i32 = 1;

pub(crate) fn normalize_message_pin_scope(scope: i32) -> i32 {
    if scope == MESSAGE_PIN_SCOPE_SELF {
        MESSAGE_PIN_SCOPE_SELF
    } else {
        MESSAGE_PIN_SCOPE_CONVERSATION
    }
}

#[derive(Debug, Clone)]
pub enum MessageLocalUpdate {
    None,
    UpdateContent {
        message_id: String,
        new_content: Vec<u8>,
    },
    SetPinned {
        message_id: String,
        pinned: bool,
    },
    Delete {
        message_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct MessageMutationPlan {
    pub transport_action: MessageTransportAction,
    pub local_update: MessageLocalUpdate,
}

impl MessageMutationPlan {
    pub fn conversation_id(&self) -> &str {
        self.transport_action.conversation_id()
    }

    pub fn server_msg_id(&self) -> Option<&str> {
        self.transport_action.server_msg_id()
    }
}

pub struct MessageMutationService;

impl MessageMutationService {
    pub fn plan_recall(
        &self,
        actor: &MessageActor,
        target: &ResolvedMessage,
    ) -> Result<MessageMutationPlan> {
        if target.sender_id() != actor.user_id {
            return Err(CoreSdkError::localized(
                ErrorCode::PermissionDenied,
                "sdk.message.recall.not_allowed",
            ));
        }
        Ok(MessageMutationPlan {
            transport_action: MessageTransportAction::Recall {
                conversation_id: target.conversation_id().to_string(),
                server_msg_id: target.server_id().to_string(),
            },
            local_update: MessageLocalUpdate::None,
        })
    }

    pub fn plan_edit(
        &self,
        actor: &MessageActor,
        conversation_id: &str,
        target: &ResolvedMessage,
        new_content: Vec<u8>,
    ) -> Result<MessageMutationPlan> {
        if target.sender_id() != actor.user_id || target.message.content_restricted() {
            return Err(CoreSdkError::localized(
                ErrorCode::PermissionDenied,
                "sdk.message.edit.not_allowed",
            ));
        }
        Ok(MessageMutationPlan {
            transport_action: MessageTransportAction::Edit {
                conversation_id: conversation_id.to_string(),
                server_msg_id: target.server_id().to_string(),
                new_content: new_content.clone(),
                reason: String::new(),
                show_edited_mark: true,
            },
            local_update: MessageLocalUpdate::UpdateContent {
                message_id: target.server_id().to_string(),
                new_content,
            },
        })
    }

    pub fn plan_delete_for_self(
        &self,
        actor: &MessageActor,
        target: &ResolvedMessage,
        reason: Option<String>,
    ) -> MessageMutationPlan {
        MessageMutationPlan {
            transport_action: MessageTransportAction::Delete {
                conversation_id: target.conversation_id().to_string(),
                server_msg_id: target.server_id().to_string(),
                delete_type: DELETE_TYPE_SOFT,
                scope: DELETE_SCOPE_USER_PRIVATE,
                reason,
                notify_others: false,
                target_user_id: Some(actor.user_id.clone()),
            },
            local_update: MessageLocalUpdate::Delete {
                message_id: target.server_id().to_string(),
            },
        }
    }

    pub fn plan_delete_for_everyone(
        &self,
        actor: &MessageActor,
        target: &ResolvedMessage,
        reason: Option<String>,
    ) -> Result<MessageMutationPlan> {
        if target.sender_id() != actor.user_id {
            return Err(CoreSdkError::localized(
                ErrorCode::PermissionDenied,
                "sdk.message.delete.for_everyone.not_allowed",
            ));
        }
        Ok(MessageMutationPlan {
            transport_action: MessageTransportAction::Delete {
                conversation_id: target.conversation_id().to_string(),
                server_msg_id: target.server_id().to_string(),
                delete_type: DELETE_TYPE_SOFT,
                scope: DELETE_SCOPE_CONVERSATION_GLOBAL,
                reason,
                notify_others: true,
                target_user_id: None,
            },
            local_update: MessageLocalUpdate::Delete {
                message_id: target.server_id().to_string(),
            },
        })
    }

    pub fn plan_reaction(
        &self,
        actor: &MessageActor,
        conversation_id: &str,
        server_msg_id: &str,
        emoji: &str,
        action: ReactionAction,
    ) -> MessageMutationPlan {
        MessageMutationPlan {
            transport_action: MessageTransportAction::Reaction {
                conversation_id: conversation_id.to_string(),
                server_msg_id: server_msg_id.to_string(),
                user_id: actor.user_id.clone(),
                emoji: emoji.to_string(),
                action: action as i32,
            },
            local_update: MessageLocalUpdate::None,
        }
    }

    pub fn plan_pin(
        &self,
        actor: &MessageActor,
        conversation_id: &str,
        server_msg_id: &str,
        scope: i32,
    ) -> MessageMutationPlan {
        let scope = normalize_message_pin_scope(scope);
        MessageMutationPlan {
            transport_action: MessageTransportAction::Pin {
                conversation_id: conversation_id.to_string(),
                server_msg_id: server_msg_id.to_string(),
                pinned_by: actor.user_id.clone(),
                scope,
            },
            local_update: MessageLocalUpdate::SetPinned {
                message_id: server_msg_id.to_string(),
                pinned: true,
            },
        }
    }

    pub fn plan_unpin(
        &self,
        actor: &MessageActor,
        conversation_id: &str,
        server_msg_id: &str,
        scope: i32,
    ) -> MessageMutationPlan {
        let scope = normalize_message_pin_scope(scope);
        MessageMutationPlan {
            transport_action: MessageTransportAction::Unpin {
                conversation_id: conversation_id.to_string(),
                server_msg_id: server_msg_id.to_string(),
                unpinned_by: actor.user_id.clone(),
                scope,
            },
            local_update: MessageLocalUpdate::SetPinned {
                message_id: server_msg_id.to_string(),
                pinned: false,
            },
        }
    }

    pub fn plan_mark(
        &self,
        actor: &MessageActor,
        conversation_id: &str,
        server_msg_id: &str,
        mark_type: MarkType,
        color: &str,
    ) -> MessageMutationPlan {
        MessageMutationPlan {
            transport_action: MessageTransportAction::Mark {
                conversation_id: conversation_id.to_string(),
                server_msg_id: server_msg_id.to_string(),
                user_id: actor.user_id.clone(),
                mark_type: mark_type as i32,
                color: color.to_string(),
            },
            local_update: MessageLocalUpdate::None,
        }
    }

    pub fn plan_unmark(
        &self,
        actor: &MessageActor,
        conversation_id: &str,
        server_msg_id: &str,
        mark_type: MarkType,
    ) -> MessageMutationPlan {
        MessageMutationPlan {
            transport_action: MessageTransportAction::Unmark {
                conversation_id: conversation_id.to_string(),
                server_msg_id: server_msg_id.to_string(),
                user_id: actor.user_id.clone(),
                mark_type: mark_type as i32,
            },
            local_update: MessageLocalUpdate::None,
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/policy/mutation/tests.rs"]
mod tests;
