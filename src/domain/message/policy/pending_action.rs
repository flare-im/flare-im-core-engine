//! Reactions and delete-for-me kept for the server: only the final state per target is sent.

use crate::domain::MessageTransportAction;
use crate::domain::message::model::transport::PendingAction;

/// Queues `action` behind `pending` and returns whether it still has to reach the server.
///
/// One entry per reaction (message, user, emoji) and per deleted message. An opposite reaction
/// that was never sent cancels out: the server still has the state it had. Once a send of the
/// target went unanswered (`attempted`) the server's state is unknown, so later states replace
/// the entry and keep that mark: the final state is always sent.
pub(crate) fn queue_pending_action(
    pending: &mut Vec<PendingAction>,
    action: MessageTransportAction,
) -> bool {
    let Some(index) = pending
        .iter()
        .position(|queued| same_target(&queued.action, &action))
    else {
        pending.push(PendingAction {
            action,
            attempted: false,
        });
        return true;
    };
    if !pending[index].attempted && reverses(&pending[index].action, &action) {
        pending.remove(index);
        return false;
    }
    pending[index].action = action;
    true
}

fn same_target(a: &MessageTransportAction, b: &MessageTransportAction) -> bool {
    match (a, b) {
        (
            MessageTransportAction::Reaction {
                server_msg_id: a_message,
                user_id: a_user,
                emoji: a_emoji,
                ..
            },
            MessageTransportAction::Reaction {
                server_msg_id: b_message,
                user_id: b_user,
                emoji: b_emoji,
                ..
            },
        ) => a_message == b_message && a_user == b_user && a_emoji == b_emoji,
        (
            MessageTransportAction::Delete {
                server_msg_id: a_message,
                ..
            },
            MessageTransportAction::Delete {
                server_msg_id: b_message,
                ..
            },
        ) => a_message == b_message,
        _ => false,
    }
}

fn reverses(queued: &MessageTransportAction, next: &MessageTransportAction) -> bool {
    matches!(
        (queued, next),
        (
            MessageTransportAction::Reaction { action: queued, .. },
            MessageTransportAction::Reaction { action: next, .. },
        ) if queued != next
    )
}
