use super::{MessageLocalUpdate, MessageMutationService};
use crate::domain::IMMessage;
use crate::domain::message::model::{MarkType, ReactionAction};
use crate::domain::{MessageActor, MessageTransportAction, ResolvedMessage};
use flare_im_core_protocol_grpc_types::common::Message;

fn resolved_message(sender_id: &str) -> ResolvedMessage {
    let message = IMMessage {
        conversation_id: "c1".to_string(),
        server_id: "s1".to_string(),
        sender_id: sender_id.to_string(),
        ..Default::default()
    };
    ResolvedMessage::new(message)
}

#[test]
fn edit_produces_edit_transport_and_local_content_update() {
    let service = MessageMutationService;
    let new_content = vec![1, 2, 3];

    let actor = MessageActor::require("u1".to_string()).unwrap();
    let plan = service
        .plan_edit(&actor, "c1", &resolved_message("u1"), new_content.clone())
        .unwrap();

    match plan.transport_action {
        MessageTransportAction::Edit {
            conversation_id,
            server_msg_id,
            new_content: transport_content,
            show_edited_mark,
            ..
        } => {
            assert_eq!(conversation_id, "c1");
            assert_eq!(server_msg_id, "s1");
            assert_eq!(transport_content, new_content);
            assert!(show_edited_mark);
        }
        _ => panic!("expected edit transport action"),
    }

    match plan.local_update {
        MessageLocalUpdate::UpdateContent {
            message_id,
            new_content: local_content,
        } => {
            assert_eq!(message_id, "s1");
            assert_eq!(local_content, vec![1, 2, 3]);
        }
        _ => panic!("expected local content update"),
    }
}

#[test]
fn reaction_produces_reaction_transport_without_local_shadow_update() {
    let service = MessageMutationService;
    let actor = MessageActor::require("u1".to_string()).unwrap();

    let plan = service.plan_reaction(&actor, "c1", "s1", "👍", ReactionAction::Add);

    match plan.transport_action {
        MessageTransportAction::Reaction {
            conversation_id,
            server_msg_id,
            user_id,
            emoji,
            action,
        } => {
            assert_eq!(conversation_id, "c1");
            assert_eq!(server_msg_id, "s1");
            assert_eq!(user_id, "u1");
            assert_eq!(emoji, "👍");
            assert_eq!(action, ReactionAction::Add as i32);
        }
        _ => panic!("expected reaction transport action"),
    }
    assert!(matches!(plan.local_update, MessageLocalUpdate::None));
}

#[test]
fn mark_and_unmark_produce_typed_transport_actions_without_local_shadow_update() {
    let service = MessageMutationService;
    let actor = MessageActor::require("u1".to_string()).unwrap();

    let mark = service.plan_mark(&actor, "c1", "s1", MarkType::Todo, "#7c3aed");
    match mark.transport_action {
        MessageTransportAction::Mark {
            conversation_id,
            server_msg_id,
            user_id,
            mark_type,
            color,
        } => {
            assert_eq!(conversation_id, "c1");
            assert_eq!(server_msg_id, "s1");
            assert_eq!(user_id, "u1");
            assert_eq!(mark_type, MarkType::Todo as i32);
            assert_eq!(color, "#7c3aed");
        }
        _ => panic!("expected mark transport action"),
    }
    assert!(matches!(mark.local_update, MessageLocalUpdate::None));

    let unmark = service.plan_unmark(&actor, "c1", "s1", MarkType::Todo);
    match unmark.transport_action {
        MessageTransportAction::Unmark {
            conversation_id,
            server_msg_id,
            user_id,
            mark_type,
        } => {
            assert_eq!(conversation_id, "c1");
            assert_eq!(server_msg_id, "s1");
            assert_eq!(user_id, "u1");
            assert_eq!(mark_type, MarkType::Todo as i32);
        }
        _ => panic!("expected unmark transport action"),
    }
    assert!(matches!(unmark.local_update, MessageLocalUpdate::None));
}

#[test]
fn delete_for_everyone_requires_sender_match_actor() {
    let service = MessageMutationService;
    let actor = MessageActor::require("u1".to_string()).unwrap();
    let message = IMMessage {
        conversation_id: "c1".to_string(),
        server_id: "s1".to_string(),
        sender_id: "u2".to_string(),
        ..Default::default()
    };

    let result = service.plan_delete_for_everyone(&actor, &ResolvedMessage::new(message), None);

    assert!(result.is_err());
}

#[test]
fn delete_for_self_produces_delete_transport_and_local_delete() {
    let service = MessageMutationService;
    let actor = MessageActor::require("u1".to_string()).unwrap();

    let plan = service.plan_delete_for_self(&actor, &resolved_message("u1"), Some("r".to_string()));

    match plan.transport_action {
        MessageTransportAction::Delete {
            conversation_id,
            server_msg_id,
            notify_others,
            ..
        } => {
            assert_eq!(conversation_id, "c1");
            assert_eq!(server_msg_id, "s1");
            assert!(!notify_others);
        }
        _ => panic!("expected delete transport action"),
    }

    match plan.local_update {
        MessageLocalUpdate::Delete { message_id } => assert_eq!(message_id, "s1"),
        _ => panic!("expected local delete update"),
    }
}

#[test]
fn pin_produces_pin_transport_and_local_flag_update() {
    let service = MessageMutationService;
    let actor = MessageActor::require("u1".to_string()).unwrap();

    let plan = service.plan_pin(&actor, "c1", "s1", super::MESSAGE_PIN_SCOPE_SELF);

    match plan.transport_action {
        MessageTransportAction::Pin {
            conversation_id,
            server_msg_id,
            pinned_by,
            scope,
        } => {
            assert_eq!(conversation_id, "c1");
            assert_eq!(server_msg_id, "s1");
            assert_eq!(pinned_by, "u1");
            assert_eq!(scope, super::MESSAGE_PIN_SCOPE_SELF);
        }
        _ => panic!("expected pin transport action"),
    }

    match plan.local_update {
        MessageLocalUpdate::SetPinned { message_id, pinned } => {
            assert_eq!(message_id, "s1");
            assert!(pinned);
        }
        _ => panic!("expected local pinned update"),
    }
}

#[test]
fn unpin_produces_unpin_transport_and_local_flag_update() {
    let service = MessageMutationService;
    let actor = MessageActor::require("u1".to_string()).unwrap();

    let plan = service.plan_unpin(&actor, "c1", "s1", super::MESSAGE_PIN_SCOPE_SELF);

    match plan.transport_action {
        MessageTransportAction::Unpin {
            conversation_id,
            server_msg_id,
            unpinned_by,
            scope,
        } => {
            assert_eq!(conversation_id, "c1");
            assert_eq!(server_msg_id, "s1");
            assert_eq!(unpinned_by, "u1");
            assert_eq!(scope, super::MESSAGE_PIN_SCOPE_SELF);
        }
        _ => panic!("expected unpin transport action"),
    }

    match plan.local_update {
        MessageLocalUpdate::SetPinned { message_id, pinned } => {
            assert_eq!(message_id, "s1");
            assert!(!pinned);
        }
        _ => panic!("expected local unpinned update"),
    }
}

#[test]
fn pin_scope_defaults_to_conversation_scope_when_invalid() {
    let service = MessageMutationService;
    let actor = MessageActor::require("u1".to_string()).unwrap();

    let plan = service.plan_pin(&actor, "c1", "s1", 99);

    match plan.transport_action {
        MessageTransportAction::Pin { scope, .. } => {
            assert_eq!(scope, super::MESSAGE_PIN_SCOPE_CONVERSATION);
        }
        _ => panic!("expected pin transport action"),
    }
}
