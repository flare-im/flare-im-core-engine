use std::collections::{HashMap, VecDeque};

use crate::application::queries::presence::{PresenceFreshness, UserPresenceDto};
use crate::events::PresenceChangeOrigin;

const MAX_PRESENCE_ENTRIES: usize = 1_024;
const REVALIDATE_AFTER_MS: i64 = 30_000;

pub(super) struct RefreshPeer {
    pub(super) id: String,
    ticket: u64,
    previous_version: Option<u64>,
}

#[derive(Default)]
pub(super) struct PresenceCache {
    owner: String,
    entries: HashMap<String, UserPresenceDto>,
    added: VecDeque<String>,
    revision: u64,
    reset_epoch: u64,
    pending: HashMap<String, u64>,
}

impl PresenceCache {
    pub(super) fn select_owner(&mut self, owner: &str) {
        if self.owner != owner {
            self.clear();
            self.owner = owner.to_owned();
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.added.clear();
        self.pending.clear();
        self.reset_epoch = self.reset_epoch.wrapping_add(1);
    }

    pub(super) fn reset_epoch(&self) -> u64 {
        self.reset_epoch
    }

    pub(super) fn get(&self, owner: &str, id: &str) -> Option<&UserPresenceDto> {
        (self.owner == owner)
            .then(|| self.entries.get(id))
            .flatten()
    }

    pub(super) fn local_version(&self, owner: &str, id: &str) -> Option<u64> {
        self.get(owner, id)
            .and_then(|entry| entry.freshness.local_version)
    }

    pub(super) fn apply_hint(&mut self, owner: &str, id: String, mut presence: UserPresenceDto) {
        if self.owner != owner {
            return;
        }
        let synced_at = self
            .entries
            .get(&id)
            .and_then(|entry| entry.freshness.last_synced_at);
        presence.freshness = self.advance_freshness(synced_at);
        self.insert(id, presence);
    }

    fn advance_freshness(&mut self, last_synced_at: Option<i64>) -> PresenceFreshness {
        self.revision = self.revision.saturating_add(1);
        PresenceFreshness {
            local_version: Some(self.revision),
            last_synced_at,
            first_sync_complete: last_synced_at.is_some(),
        }
    }

    fn insert(&mut self, id: String, presence: UserPresenceDto) {
        if let Some(previous) = self.entries.get_mut(&id) {
            *previous = presence;
            return;
        }
        if self.entries.len() == MAX_PRESENCE_ENTRIES
            && let Some(oldest) = self.added.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.added.push_back(id.clone());
        self.entries.insert(id, presence);
    }

    pub(super) fn reserve_refresh(
        &mut self,
        owner: &str,
        id: &str,
        now: i64,
    ) -> Option<RefreshPeer> {
        if self.owner != owner
            || self.pending.len() >= MAX_PRESENCE_ENTRIES
            || self.pending.contains_key(id)
        {
            return None;
        }
        let freshness = self.entries.get(id).map(|entry| entry.freshness);
        if freshness
            .and_then(|state| state.last_synced_at)
            .is_some_and(|synced_at| now.saturating_sub(synced_at) < REVALIDATE_AFTER_MS)
        {
            return None;
        }
        self.revision = self.revision.saturating_add(1);
        self.pending.insert(id.to_owned(), self.revision);
        Some(RefreshPeer {
            id: id.to_owned(),
            ticket: self.revision,
            previous_version: freshness.and_then(|state| state.local_version),
        })
    }

    pub(super) fn complete_refresh(
        &mut self,
        owner: &str,
        peer: RefreshPeer,
        fetched: Option<UserPresenceDto>,
        synced_at: i64,
    ) -> Option<(String, String, PresenceChangeOrigin)> {
        if self.owner != owner || self.pending.get(&peer.id) != Some(&peer.ticket) {
            return None;
        }
        self.pending.remove(&peer.id);
        self.apply_snapshot(owner, peer.id, peer.previous_version, fetched?, synced_at)
    }

    pub(super) fn apply_snapshot(
        &mut self,
        owner: &str,
        id: String,
        previous_version: Option<u64>,
        mut fetched: UserPresenceDto,
        synced_at: i64,
    ) -> Option<(String, String, PresenceChangeOrigin)> {
        if self.owner != owner {
            return None;
        }
        let current = self.get(owner, &id);
        let freshness = current.map(|entry| entry.freshness).unwrap_or_default();
        if freshness.local_version != previous_version {
            return None;
        }
        // Compare the visible state and notify when the first snapshot becomes available.
        fetched.freshness = freshness;
        let changed = !freshness.first_sync_complete || current != Some(&fetched);
        fetched.freshness = self.advance_freshness(Some(synced_at));
        let change = changed.then(|| {
            (
                id.clone(),
                fetched.status.clone(),
                PresenceChangeOrigin::Snapshot {
                    online: fetched.is_online,
                    known: fetched.is_known(),
                },
            )
        });
        self.insert(id, fetched);
        change
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/presence/cache/tests.rs"]
mod tests;
