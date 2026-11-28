//! Defaults for the host storage integration contract.

use std::sync::Arc;

use crate::domain::{SyncCursorStore, TimelineCoverageStore};
use crate::extension::storage::{StoreProvider, cache::StorageCache};

/// A volatile account store with message, conversation and outbox support.
pub fn in_memory_im_provider() -> StoreProvider {
    crate::runtime::assembler::storage::in_memory_im_provider()
}

/// A coherent hot cache for a write-through storage adapter.
pub fn in_memory_cache() -> StorageCache {
    crate::runtime::assembler::storage::in_memory_cache()
}

/// Store timeline coverage ranges through the adapter's durable cursor port.
pub fn timeline_coverage_for(cursors: Arc<dyn SyncCursorStore>) -> Arc<dyn TimelineCoverageStore> {
    crate::runtime::assembler::storage::timeline_coverage_for(cursors)
}
