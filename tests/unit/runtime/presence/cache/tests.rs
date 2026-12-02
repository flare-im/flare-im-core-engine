use super::*;
use crate::runtime::presence::PresenceEngine;

#[test]
fn presence_cache_evicts_oldest_and_keeps_updates_in_place() {
    let mut cache = PresenceCache::default();
    cache.select_owner("account");
    for index in 0..MAX_PRESENCE_ENTRIES {
        let id = index.to_string();
        cache.apply_hint("account", id.clone(), PresenceEngine::offline(&id));
    }
    cache.apply_hint("account", "1".into(), PresenceEngine::offline("updated"));
    cache.apply_hint("account", "new".into(), PresenceEngine::offline("new"));
    assert_eq!(cache.entries.len(), MAX_PRESENCE_ENTRIES);
    assert!(cache.get("account", "0").is_none());
    assert_eq!(cache.get("account", "1").unwrap().user_id, "updated");
}

#[test]
fn cache_owner_changes_clear_entries_and_ignore_previous_owner_writes() {
    let mut cache = PresenceCache::default();
    cache.select_owner("account-a");
    cache.apply_hint("account-a", "peer".into(), PresenceEngine::offline("peer"));
    assert!(cache.get("account-b", "peer").is_none());

    cache.select_owner("account-b");
    cache.apply_hint(
        "account-a",
        "previous".into(),
        PresenceEngine::offline("previous"),
    );
    assert!(cache.get("account-b", "peer").is_none());
    assert!(cache.get("account-b", "previous").is_none());
    assert!(cache.entries.is_empty());
}

#[test]
fn an_earlier_snapshot_cannot_replace_a_newer_hint() {
    let mut cache = PresenceCache::default();
    cache.select_owner("viewer");
    let peer = cache.reserve_refresh("viewer", "peer", 10).unwrap();
    assert!(cache.reserve_refresh("viewer", "peer", 11).is_none());

    let mut online = PresenceEngine::offline("peer");
    online.is_online = true;
    cache.apply_hint("viewer", "peer".into(), online);

    let offline = PresenceEngine::offline("peer");
    assert!(
        cache
            .complete_refresh("viewer", peer, Some(offline), 20)
            .is_none()
    );
    let current = cache.get("viewer", "peer").unwrap();
    assert!(current.is_online);
    assert!(!current.freshness.first_sync_complete);
}

#[test]
fn presence_hints_advance_the_version_and_retain_the_snapshot_time() {
    let mut cache = PresenceCache::default();
    cache.select_owner("viewer");
    let peer = cache.reserve_refresh("viewer", "peer", 20).unwrap();
    let offline = PresenceEngine::offline("peer");
    assert!(
        cache
            .complete_refresh("viewer", peer, Some(offline), 40)
            .is_some()
    );
    let fetched = cache.get("viewer", "peer").unwrap().freshness;
    assert_eq!(fetched.last_synced_at, Some(40));
    assert!(fetched.first_sync_complete);
    assert!(cache.reserve_refresh("viewer", "peer", 50).is_none());

    cache.apply_hint("viewer", "peer".into(), PresenceEngine::offline("peer"));
    let hinted = &cache.get("viewer", "peer").unwrap().freshness;
    assert!(hinted.local_version > fetched.local_version);
    assert_eq!(hinted.last_synced_at, Some(40));
    assert!(hinted.first_sync_complete);

    cache.select_owner("other");
    assert!(cache.get("other", "peer").is_none());
    cache.apply_hint("other", "peer".into(), PresenceEngine::offline("peer"));
    let initial = &cache.get("other", "peer").unwrap().freshness;
    assert_eq!(initial.last_synced_at, None);
    assert!(!initial.first_sync_complete);
}
