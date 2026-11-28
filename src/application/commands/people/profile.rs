//! Commits profile data and publishes refreshes to the same account's projections.

use std::collections::BTreeSet;

use crate::domain::people::event::NameChange;
use crate::domain::transaction::StorePorts;
use crate::domain::{ParticipantDisplaySnapshot, UserProfile};
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{ConversationEvent, EventBus, SdkEvent};

pub(crate) async fn apply_user_profiles(
    stores: &StorePorts,
    bus: &EventBus,
    profiles: &[UserProfile],
) -> Result<()> {
    let mut affected = BTreeSet::new();
    for profile in profiles {
        affected.extend(crate::extension::storage::apply_core_profile(stores, profile).await?);
    }
    publish_conversation_updates(bus, affected);
    bus.publish_name_change(NameChange::users(
        profiles.iter().map(|profile| profile.user_id.as_str()),
    ));
    Ok(())
}

pub(crate) async fn apply_participant_display(
    stores: &StorePorts,
    bus: &EventBus,
    snapshots: &[ParticipantDisplaySnapshot],
) -> Result<()> {
    let affected = crate::extension::storage::apply_participant_display(
        stores.conversations.as_ref(),
        snapshots,
    )
    .await?;
    bus.publish_name_change(NameChange::written_member_nicknames(snapshots, &affected));
    publish_conversation_updates(bus, affected);
    Ok(())
}

fn publish_conversation_updates(bus: &EventBus, affected: impl IntoIterator<Item = String>) {
    for conversation_id in affected {
        bus.emit(SdkEvent::Conversation(ConversationEvent::Updated {
            conversation_id,
        }));
    }
}
