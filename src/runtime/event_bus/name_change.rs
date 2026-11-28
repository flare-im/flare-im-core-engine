//! Merge name projection notices for active runtime views.

use std::sync::{Arc, Mutex, MutexGuard, Weak};

use crate::domain::people::event::NameChange;
use crate::events::port::{NameChangeInbox, NameChangeReceiver};

/// The in-process listeners of [`NameChange`] notices.
#[derive(Clone, Default)]
pub(crate) struct NameChangeListeners {
    inboxes: Arc<Mutex<Vec<Weak<NameChangeInbox>>>>,
}

impl NameChangeListeners {
    pub fn subscribe(&self) -> NameChangeReceiver {
        let inbox = Arc::new(NameChangeInbox::default());
        self.inboxes().push(Arc::downgrade(&inbox));
        NameChangeReceiver { inbox }
    }

    /// Merges the change into every listener's pending changes and wakes it; listeners that
    /// went away are dropped. An empty change is not handed out.
    pub fn publish(&self, change: NameChange) {
        if change.is_empty() {
            return;
        }
        self.inboxes().retain(|inbox| match inbox.upgrade() {
            Some(inbox) => {
                inbox.pending().merge(change.clone());
                inbox.wake.notify_one();
                true
            }
            None => false,
        });
    }

    fn inboxes(&self) -> MutexGuard<'_, Vec<Weak<NameChangeInbox>>> {
        self.inboxes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/event_bus/name_change/tests.rs"]
mod tests;
