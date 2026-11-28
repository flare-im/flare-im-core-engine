//! Extension tasks and their account-scoped execution context.

use std::pin::Pin;
use std::sync::Arc;

use crate::domain::SyncCursorStore;
use crate::domain::sync::model::{
    SyncCheckpoint, SyncFailurePolicy, SyncMode, SyncRunContext, SyncTaskResult,
};
use crate::domain::sync::port::SyncProgressReporter;
use crate::error::{CoreSdkError, Result};
use crate::extension::storage::StoreProvider;

/// 同步任务执行错误
pub type SyncError = CoreSdkError;

/// 同步任务执行结果类型
pub type SyncResult<T> = std::result::Result<T, SyncError>;

const PREFIX: &str = "sync:checkpoint:";

fn key(task_id: &str) -> String {
    format!("{PREFIX}{task_id}")
}

/// 检查点存储抽象（基于 SyncCursorStore）
pub struct CheckpointStore {
    cursors: std::sync::Arc<dyn SyncCursorStore>,
}

impl CheckpointStore {
    pub fn new(cursors: std::sync::Arc<dyn SyncCursorStore>) -> Self {
        Self { cursors }
    }

    /// 加载任务检查点
    pub async fn load(&self, task_id: &str) -> Result<SyncCheckpoint> {
        let k = key(task_id);
        let cursor = self.cursors.get_raw(&k).await?;
        Ok(SyncCheckpoint::new(task_id.to_string(), cursor))
    }

    /// 保存任务检查点
    pub async fn save(&self, cp: &SyncCheckpoint) -> Result<()> {
        let k = key(&cp.task_id);
        match &cp.cursor {
            Some(c) => self.cursors.save_raw(&k, c).await,
            None => Ok(()), // 不写入空游标，保留旧值或由调用方删除
        }
    }
}

/// 同一 sync phase 内共享的会话列表快照：Background 阶段 messages/read_states/settings/key_events
/// 四任务并行、各自 `conversations.list()`（带 latest-visible-message JOIN 的重查询）——共享后 ×4→×1。
/// 惰性初始化；同 phase 各任务看到同一份一致快照（并行下反而比各查各的更一致）。
#[derive(Clone, Default)]
pub struct SharedConversationsSnapshot {
    cell: Arc<tokio::sync::OnceCell<Arc<Vec<crate::domain::Conversation>>>>,
}

impl SharedConversationsSnapshot {
    pub async fn load(
        &self,
        store: &StoreProvider,
    ) -> crate::error::Result<Arc<Vec<crate::domain::Conversation>>> {
        self.cell
            .get_or_try_init(|| async { store.conversations.list().await.map(Arc::new) })
            .await
            .cloned()
    }
}

/// 执行时由引擎注入：store、进度上报、检查点（不包含协议能力，任务自行持有处理器并调用）。
#[derive(Clone)]
pub struct SyncContext {
    pub user_id: String,
    pub task_id: String,
    pub run: SyncRunContext,
    pub store: StoreProvider,
    pub progress: Option<Arc<dyn SyncProgressReporter>>,
    pub checkpoint_store: Option<Arc<CheckpointStore>>,
    /// 同 phase 共享的会话列表快照（惰性，一次查询多任务复用）。
    pub conversations: SharedConversationsSnapshot,
}

impl SyncContext {
    pub fn report_progress(&self, detail: impl Into<String>) {
        if let Some(ref p) = self.progress {
            p.report_current(detail.into());
        }
    }

    /// 取本 phase 共享的会话列表快照（首个调用者触发一次 `conversations.list()`）。
    pub async fn conversations_snapshot(
        &self,
    ) -> crate::error::Result<Arc<Vec<crate::domain::Conversation>>> {
        self.conversations.load(&self.store).await
    }

    pub async fn load_checkpoint(&self) -> crate::error::Result<Option<SyncCheckpoint>> {
        let Some(ref store) = self.checkpoint_store else {
            return Ok(None);
        };
        let cp = store.load(&self.task_id).await?;
        Ok(if cp.cursor.is_some() { Some(cp) } else { None })
    }

    pub async fn save_checkpoint(
        &self,
        cursor: Option<impl AsRef<str>>,
    ) -> crate::error::Result<()> {
        let Some(ref store) = self.checkpoint_store else {
            return Ok(());
        };
        let cp = SyncCheckpoint::new(self.task_id.clone(), cursor.map(|c| c.as_ref().to_string()));
        store.save(&cp).await
    }
}

pub trait SyncTask: Send + Sync {
    fn id(&self) -> &'static str;
    fn mode(&self) -> SyncMode {
        SyncMode::Background
    }
    fn failure_policy(&self) -> SyncFailurePolicy {
        match self.mode() {
            SyncMode::Init => SyncFailurePolicy::FailRun,
            SyncMode::Background => SyncFailurePolicy::Continue,
        }
    }
    fn weight(&self) -> u32 {
        1
    }
    fn execute(
        &self,
        ctx: SyncContext,
    ) -> Pin<Box<dyn std::future::Future<Output = SyncResult<SyncTaskResult>> + Send>>;
}
