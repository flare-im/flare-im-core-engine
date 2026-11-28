use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;

use super::{CursorBackedTimelineCoverageStore, MemoryTimelineCoverageStore, contract};
use crate::domain::{
    SeqRange, SyncCursorReader, SyncCursorVo, SyncCursorWriter, TimelineCoverageStore,
};
use crate::error::Result;
use crate::infrastructure::persistence::MemorySyncCursorStore;

#[tokio::test]
async fn the_memory_store_follows_the_contract() {
    contract::assert_store_contract(&MemoryTimelineCoverageStore::new()).await;
}

#[tokio::test]
async fn the_cursor_backed_store_follows_the_contract() {
    let store = CursorBackedTimelineCoverageStore::new(Arc::new(MemorySyncCursorStore::new()));
    contract::assert_store_contract(&store).await;
}

/// 浏览器端的游标仓储：内存热路径，每次写游标再交给宿主持久化（这里记进 `persisted`）。
struct HostPersistedCursors {
    inner: MemorySyncCursorStore,
    persisted: Arc<StdMutex<HashMap<String, String>>>,
}

#[async_trait]
impl SyncCursorReader for HostPersistedCursors {
    async fn get_raw(&self, key: &str) -> Result<Option<String>> {
        self.inner.get_raw(key).await
    }

    async fn get_conversation_cursor(
        &self,
        user_id: &str,
        conversation_id: &str,
    ) -> Result<Option<SyncCursorVo>> {
        self.inner
            .get_conversation_cursor(user_id, conversation_id)
            .await
    }
}

#[async_trait]
impl SyncCursorWriter for HostPersistedCursors {
    async fn save_raw(&self, key: &str, cursor: &str) -> Result<()> {
        self.inner.save_raw(key, cursor).await?;
        self.persisted
            .lock()
            .unwrap()
            .insert(key.to_string(), cursor.to_string());
        Ok(())
    }

    async fn save_conversation_cursor(&self, cursor: &SyncCursorVo) -> Result<()> {
        self.inner.save_conversation_cursor(cursor).await
    }
}

/// 与 IndexedDB 存储的启动路径相同：宿主快照里的游标键值逐条 `save_raw` 回内存仓储，
/// 区间从同一组键值读回，逐段不变。
#[tokio::test]
async fn ranges_written_through_the_host_come_back_after_a_reload() {
    let persisted = Arc::new(StdMutex::new(HashMap::new()));
    let before = CursorBackedTimelineCoverageStore::new(Arc::new(HostPersistedCursors {
        inner: MemorySyncCursorStore::new(),
        persisted: persisted.clone(),
    }));
    for (from, to) in [(980, 1000), (1, 36), (37, 40)] {
        before
            .add("c1", SeqRange::new(from, to).unwrap())
            .await
            .unwrap();
    }
    before
        .add("c2", SeqRange::new(5, 6).unwrap())
        .await
        .unwrap();
    before.clear("c2").await.unwrap();

    let reloaded_cursors = MemorySyncCursorStore::new();
    let snapshot = persisted.lock().unwrap().clone();
    for (key, value) in snapshot {
        reloaded_cursors.save_raw(&key, &value).await.unwrap();
    }
    let after = CursorBackedTimelineCoverageStore::new(Arc::new(reloaded_cursors));
    assert_eq!(
        after.coverage("c1").await.unwrap(),
        before.coverage("c1").await.unwrap()
    );
    assert_eq!(
        after
            .coverage("c1")
            .await
            .unwrap()
            .ranges()
            .iter()
            .map(|range| (range.from, range.to))
            .collect::<Vec<_>>(),
        vec![(1, 40), (980, 1000)]
    );
    assert!(after.coverage("c2").await.unwrap().is_empty());
}

#[tokio::test]
async fn unreadable_stored_ranges_are_skipped() {
    let cursors = Arc::new(MemorySyncCursorStore::new());
    cursors
        .save_raw("timeline_coverage:c1", "1-5,x-9,20-10,30-31")
        .await
        .unwrap();
    let store = CursorBackedTimelineCoverageStore::new(cursors);
    assert_eq!(
        store
            .coverage("c1")
            .await
            .unwrap()
            .ranges()
            .iter()
            .map(|range| (range.from, range.to))
            .collect::<Vec<_>>(),
        vec![(1, 5), (30, 31)]
    );
}
