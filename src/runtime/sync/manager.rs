//! 同步引擎：仅任务注册与编排；协议由应用层任务在构造时注入处理器并自行调用。

use std::sync::{Arc, Mutex};

use crate::events::EventBus;
use crate::extension::storage::StoreProvider;
use crate::runtime::executor::BackgroundTask;

use super::orchestrator::Orchestrator;
use super::scheduler::AttentionRegistry;
use crate::application::commands::sync::engine::{
    domain::SyncDomain, domain_registry::SyncDomainRegistry,
};
use crate::domain::sync::model::{DomainId, SyncMode, SyncRunContext};
use crate::extension::sync::SyncTask;

pub struct SyncManager {
    tasks: Mutex<Vec<Arc<dyn SyncTask>>>,
    /// 领域无关同步注册表：业务/群/好友经 `IMClientBuilder::add_sync_domain` 注册，
    /// 由（未来的）全局流 `DomainStreamRouter` 路由。builder 期注册、运行期只读。
    domains: Mutex<SyncDomainRegistry>,
    /// 运行期共享注意力：客户端经视口 API 更新，收敛任务快照读取以做前台优先。
    attention: AttentionRegistry,
    running: Mutex<Option<BackgroundTask>>,
    background: Mutex<Vec<BackgroundTask>>,
}

impl SyncManager {
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(Vec::new()),
            domains: Mutex::new(SyncDomainRegistry::new()),
            attention: AttentionRegistry::new(),
            running: Mutex::new(None),
            background: Mutex::new(Vec::new()),
        }
    }

    /// 共享注意力句柄（引擎/任务/客户端 API 共用一份）。
    pub fn attention(&self) -> AttentionRegistry {
        self.attention.clone()
    }

    /// 注册一个同步领域（builder 期）。
    pub fn register_domain(&self, domain: Arc<dyn SyncDomain>) {
        lock_recovered(&self.domains).register(domain);
    }

    /// 已注册领域 id（诊断 / 测试 / 未来路由枚举）。
    pub fn registered_domain_ids(&self) -> Vec<DomainId> {
        lock_recovered(&self.domains).ids()
    }

    pub fn register_task_arc(&self, task: Arc<dyn SyncTask>) {
        lock_recovered(&self.tasks).push(task);
    }

    /// 导出已注册任务（供 `ClientRuntime::login` 合并子 engine 时保留业务层 Background 任务）。
    pub fn registered_tasks(&self) -> Vec<Arc<dyn SyncTask>> {
        lock_recovered(&self.tasks).clone()
    }

    pub fn run_sync(&self, user_id: &str, store: StoreProvider, bus: EventBus) {
        self.run_with_context(user_id, SyncRunContext::initial_login(), store, bus);
    }

    /// 执行全部已注册任务（任务内自行调用注入的 SyncProtocolAdapter 等）。
    pub fn run_with_context(
        &self,
        user_id: &str,
        run: SyncRunContext,
        store: StoreProvider,
        bus: EventBus,
    ) {
        self.stop_sync();
        let tasks = self.registered_tasks();
        let handle = Orchestrator::new(store, bus).run(user_id, run, tasks);
        *lock_recovered(&self.running) = Some(handle);
    }

    /// 启动不抢占当前编排的非阻塞 catch-up。
    ///
    /// 用于热重连/网络切换后仍保持 transport 可用的校准补齐：状态事件可见，但不 `stop_sync()`，
    /// 避免高频前台/网络变化打断正在进行的启动或后台收敛。
    pub fn run_nonblocking_with_context(
        &self,
        user_id: &str,
        run: SyncRunContext,
        store: StoreProvider,
        bus: EventBus,
    ) {
        let tasks = self.registered_tasks();
        let handle = Orchestrator::new(store, bus).run(user_id, run, tasks);
        let mut background = lock_recovered(&self.background);
        background.retain(|task| !task.is_finished());
        background.push(handle);
    }

    /// 立即停止当前同步编排（用于登出/被踢/断连后的会话硬重置）。
    pub fn stop_sync(&self) {
        if let Some(handle) = lock_recovered(&self.running).take() {
            handle.abort();
        }
        self.abort_background_tasks();
    }

    /// 按 task id 静默触发 Background 同步（多端私有数据补偿等）。
    pub fn spawn_background_tasks_by_ids(
        &self,
        user_id: &str,
        task_ids: &[&str],
        store: StoreProvider,
        bus: EventBus,
    ) {
        let selected: Vec<Arc<dyn SyncTask>> = self
            .registered_tasks()
            .into_iter()
            .filter(|task| {
                task.mode() == SyncMode::Background && task_ids.iter().any(|id| *id == task.id())
            })
            .collect();
        if selected.is_empty() {
            return;
        }
        let run = SyncRunContext::silent_multidevice_private_data();
        let handle = Orchestrator::new(store, bus).spawn_background_tasks(
            user_id.to_string(),
            run,
            selected,
        );
        let mut background = lock_recovered(&self.background);
        background.retain(|task| !task.is_finished());
        background.push(handle);
    }

    fn abort_background_tasks(&self) {
        let handles = lock_recovered(&self.background)
            .drain(..)
            .collect::<Vec<_>>();
        for handle in handles {
            handle.abort();
        }
    }
}

/// 毒锁恢复：持锁线程 panic 时接管内层数据继续服务——长驻管理器不因单任务 panic 拒绝服务。
fn lock_recovered<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| {
        tracing::warn!("sync manager lock poisoned, recovering");
        poisoned.into_inner()
    })
}

impl Default for SyncManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SyncManager {
    fn drop(&mut self) {
        if let Some(handle) = self.running.get_mut().ok().and_then(|h| h.take()) {
            handle.abort();
        }
        if let Ok(handles) = self.background.get_mut() {
            for handle in handles.drain(..) {
                handle.abort();
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/sync/manager/tests.rs"]
mod tests;
