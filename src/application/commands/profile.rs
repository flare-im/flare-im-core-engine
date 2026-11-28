//! Commits profile data and publishes refreshes to the same account's projections.

use std::collections::BTreeSet;

use crate::domain::{ParticipantDisplaySnapshot, UserProfile};
use crate::error::Result;
use crate::events::{ConversationEvent, EventBus, NameChange, SdkEvent};
use crate::infrastructure::persistence::StoreProvider;

pub(crate) async fn apply_user_profiles(
    stores: &StoreProvider,
    bus: &EventBus,
    profiles: &[UserProfile],
) -> Result<()> {
    let mut affected = BTreeSet::new();
    for profile in profiles {
        affected.extend(stores.apply_user_profile(profile).await?);
    }
    publish_conversation_updates(bus, affected);
    bus.publish_name_change(NameChange::users(
        profiles.iter().map(|profile| profile.user_id.as_str()),
    ));
    Ok(())
}

pub(crate) async fn apply_participant_display(
    stores: &StoreProvider,
    bus: &EventBus,
    snapshots: &[ParticipantDisplaySnapshot],
) -> Result<()> {
    let affected = stores.apply_participant_display(snapshots).await?;
    bus.publish_name_change(NameChange::written_member_nicknames(snapshots, &affected));
    publish_conversation_updates(bus, affected);
    Ok(())
}

fn publish_conversation_updates(bus: &EventBus, affected: impl IntoIterator<Item = String>) {
    for conversation_id in affected {
        bus.publish(SdkEvent::Conversation(ConversationEvent::Updated {
            conversation_id,
        }));
    }
}
