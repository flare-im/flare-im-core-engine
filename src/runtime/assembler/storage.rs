use std::sync::Arc;

use crate::domain::{SyncCursorStore, TimelineCoverageStore};
use crate::extension::storage::{StoreProvider, cache::StorageCache};
use crate::infrastructure::persistence::{CursorBackedTimelineCoverageStore, memory_im};

pub(crate) fn in_memory_im_provider() -> StoreProvider {
    memory_im::in_memory_im_provider()
}

pub(crate) fn in_memory_cache() -> StorageCache {
    memory_im::host_cache()
}

pub(crate) fn timeline_coverage_for(
    cursors: Arc<dyn SyncCursorStore>,
) -> Arc<dyn TimelineCoverageStore> {
    Arc::new(CursorBackedTimelineCoverageStore::new(cursors))
}
