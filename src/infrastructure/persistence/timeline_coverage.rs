//! 已证实连续区间的内存实现，以及存进同步游标键值的实现（浏览器 IndexedDB 存储用）。

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::{Mutex, RwLock};

use crate::domain::{SeqRange, SyncCursorStore, TimelineCoverage, TimelineCoverageStore};
use crate::error::Result;

/// 纯内存实现（内存仓储与测试）。
#[derive(Default)]
pub struct MemoryTimelineCoverageStore {
    data: RwLock<HashMap<String, TimelineCoverage>>,
}

impl MemoryTimelineCoverageStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl TimelineCoverageStore for MemoryTimelineCoverageStore {
    async fn coverage(&self, conversation_id: &str) -> Result<TimelineCoverage> {
        Ok(self
            .data
            .read()
            .await
            .get(conversation_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn add(&self, conversation_id: &str, range: SeqRange) -> Result<()> {
        self.data
            .write()
            .await
            .entry(conversation_id.to_string())
            .or_default()
            .insert(range);
        Ok(())
    }

    async fn clear(&self, conversation_id: &str) -> Result<()> {
        self.data.write().await.remove(conversation_id);
        Ok(())
    }
}

const COVERAGE_CURSOR_KEY_PREFIX: &str = "timeline_coverage:";

/// 区间在同步游标里的键：`timeline_coverage:<会话 id>`。
pub fn timeline_coverage_cursor_key(conversation_id: &str) -> String {
    format!("{COVERAGE_CURSOR_KEY_PREFIX}{conversation_id}")
}

/// 每个会话的区间存成同步游标里的一条键值（`timeline_coverage:<会话 id>` → `from-to,from-to`）。
///
/// 浏览器端的 IndexedDB 存储经 JS 宿主持久化游标键值、在启动快照里整体载回，区间随之持久化，
/// 不需要宿主新增对象仓库或方法。读写都经同一个游标仓储，写入串行化，读出时重新规范化。
pub struct CursorBackedTimelineCoverageStore {
    cursors: Arc<dyn SyncCursorStore>,
    writes: Mutex<()>,
}

impl CursorBackedTimelineCoverageStore {
    pub fn new(cursors: Arc<dyn SyncCursorStore>) -> Self {
        Self {
            cursors,
            writes: Mutex::new(()),
        }
    }
}

fn encode_coverage(coverage: &TimelineCoverage) -> String {
    coverage
        .ranges()
        .iter()
        .map(|range| format!("{}-{}", range.from, range.to))
        .collect::<Vec<_>>()
        .join(",")
}

/// 读不懂的段跳过（宁可漏标）。
fn decode_coverage(value: &str) -> TimelineCoverage {
    TimelineCoverage::from_ranges(value.split(',').filter_map(|part| {
        let (from, to) = part.trim().split_once('-')?;
        SeqRange::new(from.parse().ok()?, to.parse().ok()?)
    }))
}

#[async_trait]
impl TimelineCoverageStore for CursorBackedTimelineCoverageStore {
    async fn coverage(&self, conversation_id: &str) -> Result<TimelineCoverage> {
        Ok(self
            .cursors
            .get_raw(&timeline_coverage_cursor_key(conversation_id))
            .await?
            .map(|value| decode_coverage(&value))
            .unwrap_or_default())
    }

    async fn add(&self, conversation_id: &str, range: SeqRange) -> Result<()> {
        let _write = self.writes.lock().await;
        let mut coverage = self.coverage(conversation_id).await?;
        if coverage.insert(range) {
            self.cursors
                .save_raw(
                    &timeline_coverage_cursor_key(conversation_id),
                    &encode_coverage(&coverage),
                )
                .await?;
        }
        Ok(())
    }

    async fn clear(&self, conversation_id: &str) -> Result<()> {
        let _write = self.writes.lock().await;
        let key = timeline_coverage_cursor_key(conversation_id);
        if self.cursors.get_raw(&key).await?.is_some() {
            // 游标仓储没有删除；空值读出来就是没有区间。
            self.cursors.save_raw(&key, "").await?;
        }
        Ok(())
    }
}

/// 每个存储实现都跑的同一组区间用例。
#[cfg(test)]
#[path = "../../../tests/support/timeline_coverage_contract.rs"]
pub(crate) mod contract;

#[cfg(test)]
#[path = "../../../tests/unit/infrastructure/persistence/timeline_coverage/tests.rs"]
mod tests;
