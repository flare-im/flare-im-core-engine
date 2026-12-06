//! Account events for hosts that keep one subscription across sign-ins.
//!
//! Each sign-in publishes a fresh account bus and retires the previous one. A follower is handed
//! every newly published bus before that account connects, so it subscribes in time for the
//! account's first events instead of finding out later that its old bus closed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use crate::events::{SessionEvents, Subscription};

type Attach = Arc<dyn Fn(SessionEvents) + Send + Sync>;
type Followers = Mutex<Vec<(u64, Attach)>>;

/// The followers of one client.
#[derive(Default)]
pub(crate) struct AccountFollowers {
    next_id: AtomicU64,
    followers: Arc<Followers>,
}

impl AccountFollowers {
    /// Follows the client's accounts until the returned subscription is dropped.
    pub(crate) fn add(&self, attach: Attach) -> Subscription {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        lock(&self.followers).push((id, attach));
        let followers: Weak<Followers> = Arc::downgrade(&self.followers);
        Subscription::new(move || {
            if let Some(followers) = followers.upgrade() {
                lock(&followers).retain(|(follower, _)| *follower != id);
            }
        })
    }

    /// Hands a newly published account's events to every follower.
    pub(crate) fn publish(&self, events: &SessionEvents) {
        // Call outside the lock: a follower may drop its own guard.
        let followers: Vec<Attach> = lock(&self.followers)
            .iter()
            .map(|(_, attach)| Arc::clone(attach))
            .collect();
        for attach in followers {
            attach(events.clone());
        }
    }
}

fn lock(followers: &Followers) -> MutexGuard<'_, Vec<(u64, Attach)>> {
    followers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
