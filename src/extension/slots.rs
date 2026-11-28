//! Per-client extension state, one value per type: an extension keeps its per-client state
//! here (created on first use) instead of keeping a registry of its own.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

type Slots = Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>;

/// The extension state of one client. Cloning shares the slots.
#[derive(Clone, Default)]
pub struct ExtensionSlots(Arc<Slots>);

impl ExtensionSlots {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<TypeId, Arc<dyn Any + Send + Sync>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores `value`, returning the value of the same type it replaced.
    pub fn insert<T: Any + Send + Sync>(&self, value: Arc<T>) -> Option<Arc<T>> {
        self.slots()
            .insert(TypeId::of::<T>(), value)
            .and_then(|old| old.downcast().ok())
    }

    pub fn get<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.slots()
            .get(&TypeId::of::<T>())
            .cloned()
            .and_then(|value| value.downcast().ok())
    }

    /// The stored `T`, created with `init` the first time.
    pub fn get_or_insert_with<T: Any + Send + Sync>(&self, init: impl FnOnce() -> T) -> Arc<T> {
        let mut slots = self.slots();
        let value = slots
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Arc::new(init()))
            .clone();
        drop(slots);
        value
            .downcast()
            .unwrap_or_else(|_| unreachable!("slot keyed by its own type"))
    }

    pub fn remove<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.slots()
            .remove(&TypeId::of::<T>())
            .and_then(|value| value.downcast().ok())
    }

    /// Drops every value, as when the handle is released.
    pub fn clear(&self) {
        self.slots().clear();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/extension/slots/tests.rs"]
mod tests;
