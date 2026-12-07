use crate::domain::MessageTransportAction;
use crate::domain::sync::model::event::{Event, EventType};
use flare_im_core_protocol_grpc_types::common::event::Payload as EventPayload;
use flare_im_core_protocol_grpc_types::common::{
    MarkEvent, MessageDeleteEvent, MessageEditEvent, MessageRecallEvent, PinEvent, ReactionEvent,
    UnmarkEvent, UnpinEvent,
};
use prost::Message;

pub fn event_from_transport_action(action: &MessageTransportAction) -> Event {
    let (kind, payload) = action_payload(action);
    Event {
        conversation_id: action.conversation_id().to_owned(),
        r#type: kind as i32,
        payload: Some(payload),
        ..Default::default()
    }
}

fn action_payload(action: &MessageTransportAction) -> (EventType, EventPayload) {
    match action {
        MessageTransportAction::Recall { server_msg_id, .. } => (
            EventType::EventMessageRecall,
            EventPayload::Recall(MessageRecallEvent {
                server_msg_id: server_msg_id.clone(),
                reason: String::new(),
                time_limit_seconds: None,
                allow_admin_recall: None,
            }),
        ),
        MessageTransportAction::Edit {
            server_msg_id,
            new_content,
            reason,
            show_edited_mark,
            ..
        } => (
            EventType::EventMessageEdit,
            EventPayload::Edit(MessageEditEvent {
                server_msg_id: server_msg_id.clone(),
                new_content: flare_im_core_protocol_grpc_types::common::MessageContent::decode(
                    new_content.as_slice(),
                )
                .ok(),
                reason: reason.clone(),
                show_edited_mark: *show_edited_mark,
            }),
        ),
        MessageTransportAction::Delete {
            server_msg_id,
            delete_type,
            scope,
            reason,
            notify_others,
            target_user_id,
            ..
        } => (
            EventType::EventMessageDelete,
            EventPayload::Delete(MessageDeleteEvent {
                server_msg_id: server_msg_id.clone(),
                delete_type: Some(*delete_type),
                scope: Some(*scope),
                reason: reason.clone(),
                notify_others: Some(*notify_others),
                target_user_id: target_user_id.clone(),
            }),
        ),
        MessageTransportAction::Reaction {
            server_msg_id,
            user_id,
            emoji,
            action,
            ..
        } => (
            EventType::EventReaction,
            EventPayload::Reaction(ReactionEvent {
                server_msg_id: server_msg_id.clone(),
                user_id: user_id.clone(),
                emoji: emoji.clone(),
                action: *action,
            }),
        ),
        MessageTransportAction::Pin {
            server_msg_id,
            pinned_by,
            scope,
            ..
        } => (
            EventType::EventPin,
            EventPayload::Pin(PinEvent {
                server_msg_id: server_msg_id.clone(),
                pinned_by: pinned_by.clone(),
                scope: *scope,
                ..Default::default()
            }),
        ),
        MessageTransportAction::Unpin {
            server_msg_id,
            unpinned_by,
            scope,
            ..
        } => (
            EventType::EventUnpin,
            EventPayload::Unpin(UnpinEvent {
                server_msg_id: server_msg_id.clone(),
                unpinned_by: unpinned_by.clone(),
                scope: *scope,
            }),
        ),
        MessageTransportAction::Mark {
            server_msg_id,
            user_id,
            mark_type,
            color,
            ..
        } => (
            EventType::EventMark,
            EventPayload::Mark(MarkEvent {
                server_msg_id: server_msg_id.clone(),
                user_id: user_id.clone(),
                mark_type: *mark_type,
                color: color.clone(),
            }),
        ),
        MessageTransportAction::Unmark {
            server_msg_id,
            user_id,
            mark_type,
            ..
        } => (
            EventType::EventUnmark,
            EventPayload::Unmark(UnmarkEvent {
                server_msg_id: server_msg_id.clone(),
                user_id: user_id.clone(),
                mark_type: *mark_type,
            }),
        ),
    }
}
