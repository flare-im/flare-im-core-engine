use super::{NameChange, NameChangeListeners};
use crate::domain::ParticipantDisplaySnapshot;

#[test]
fn a_change_names_its_senders_and_member_nicknames_only_in_their_conversation() {
    let mut change = NameChange::users([" u1 ", ""]);
    change.merge(NameChange::member_nicknames([("g1", "u2")]));
    assert!(change.renames_sender("any", "u1"));
    assert!(change.renames_sender("g1", " u2"));
    assert!(
        !change.renames_sender("g2", "u2"),
        "a nickname is per conversation"
    );
    assert!(!change.renames_sender("g1", ""));
    assert_eq!(change.people_in("g1").collect::<Vec<_>>(), vec!["u1", "u2"]);
    assert_eq!(change.people_in("g2").collect::<Vec<_>>(), vec!["u1"]);
}

#[test]
fn only_the_nicknames_of_changed_conversations_are_noticed() {
    let snapshots = [
        ParticipantDisplaySnapshot::new("g1", "u1", "Ann"),
        ParticipantDisplaySnapshot::new("g2", "u1", "Ann"),
    ];
    let change = NameChange::written_member_nicknames(&snapshots, &["g2".to_string()]);
    assert_eq!(
        change.member_nicknames.into_iter().collect::<Vec<_>>(),
        vec![("g2".to_string(), "u1".to_string())]
    );
}

#[tokio::test]
async fn listeners_take_merged_changes_and_empty_changes_are_not_handed_out() {
    let listeners = NameChangeListeners::default();
    let rx = listeners.subscribe();
    let dropped = listeners.subscribe();
    drop(dropped);
    listeners.publish(NameChange::default());
    assert!(rx.try_recv().is_none(), "an empty change is not handed out");
    listeners.publish(NameChange::users(["u1"]));
    listeners.publish(NameChange::member_nicknames([("g1", "u2")]));
    let mut expected = NameChange::users(["u1"]);
    expected.merge(NameChange::member_nicknames([("g1", "u2")]));
    assert_eq!(rx.recv().await, expected, "a burst is one merged change");
    assert!(rx.try_recv().is_none());
    assert_eq!(listeners.inboxes().len(), 1, "the dropped listener is gone");

    // A change published while nobody waits still wakes the next wait.
    listeners.publish(NameChange::users(["u3"]));
    let woken = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv()).await;
    assert_eq!(woken.unwrap(), NameChange::users(["u3"]));
}
