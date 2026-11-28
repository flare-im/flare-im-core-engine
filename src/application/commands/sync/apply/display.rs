use crate::domain::conversation::model::ConversationType;
use crate::domain::{Conversation, business_name};

/// A remote Core summary without a group business name carries no profile
/// change. Explicit business profile writes still use the ordinary store path,
/// so renaming a group to an empty name remains possible.
pub(super) fn retain_projected_group_name(
    incoming: &mut Conversation,
    local: Option<&Conversation>,
) {
    if incoming.conversation_type != ConversationType::Group {
        return;
    }
    let own = [&incoming.channel_id[..], &incoming.conversation_id[..]];
    if !business_name(&incoming.display_name, &own).is_empty() {
        return;
    }
    if let Some(local) = local.filter(|local| {
        local.conversation_type == ConversationType::Group
            && local.channel_id == incoming.channel_id
            && local.conversation_id == incoming.conversation_id
    }) {
        incoming.display_name = business_name(&local.display_name, &own);
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/sync/apply/display/tests.rs"]
mod tests;
