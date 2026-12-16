//! 引擎驱动上线后的补同步：启动分类、就绪等待与低频防熵探测。

use super::*;

/// 补同步就绪的等待上限：到点还没就绪也按上线处理（同步在后台继续），不让「正在同步」一直挂着。
const SYNC_READY_CAP: Duration = Duration::from_secs(10);

impl EngineLinkDriver {
    /// 廉价判定本地是否已有当前用户可展示数据（会话非空即视为热启动）。
    /// 存在性探测（EXISTS），不拉整张带 JOIN 的列表。
    pub(super) async fn has_local_user_data(&self) -> bool {
        match self.stores.conversations.has_any().await {
            Ok(has_any) => has_any,
            Err(error) => {
                tracing::warn!(error = %error, "本地数据探测失败，按冷启动处理");
                false
            }
        }
    }

    /// 启动补同步并返回「就绪」的等待。`nonblocking=true` 走不抢占当前编排的 catch-up。
    pub(super) fn start_sync(
        &self,
        user_id: &str,
        run: SyncRunContext,
        nonblocking: bool,
    ) -> LinkFuture<()> {
        // 先订阅再启动：就绪事件不能在订阅之前发出。只订就绪事件（量小，不会被进度事件挤掉）。
        let receiver = self
            .bus
            .subscribe_filter(EventFilter::Type(SdkEventType::Sync(
                SyncEventType::Readiness,
            )));
        let run_id = run.run_id.clone();
        // T0 本地水合就绪：本地缓存此刻已可出图，UI 可立即收起骨架、不必等网络同步。
        // 始终发布（即使热启/重连的 sync 为 Silent），因 Readiness 恒对 UI 可见。
        self.bus.publish(SdkEvent::Sync(SyncNotify::Readiness {
            run: run.clone(),
            stage: ReadinessStage::LocalReady,
        }));
        if nonblocking {
            self.sync_manager.run_nonblocking_with_context(
                user_id,
                run,
                self.stores.clone(),
                self.bus.clone(),
            );
        } else {
            self.sync_manager
                .run_with_context(user_id, run, self.stores.clone(), self.bus.clone());
        }
        // 会话上线即（重）装载防熵探测（重复调用会替换并中止旧循环，幂等）。
        self.spawn_anti_entropy_probe();
        boxed(wait_until_synced(receiver, run_id))
    }

    /// 低频防熵探测：每隔 [`ANTI_ENTROPY_INTERVAL`] 做一次摘要级静默对账（O(变化)，
    /// 零增量时=1 个空响应 RPC）。兜"连接健康但下行事件被静默丢失、且无任何后续帧/触发"的
    /// 极端窗口——事件驱动触发（waterline/重连/前台）覆盖不到它。
    fn spawn_anti_entropy_probe(&self) {
        const ANTI_ENTROPY_INTERVAL: Duration = Duration::from_secs(300);
        let Some(summary_sync) = self.conversation_summary_sync.clone() else {
            return;
        };
        let current_user_id = self.current_user_id.clone();
        let task = spawn_background_task(async move {
            loop {
                delay(ANTI_ENTROPY_INTERVAL).await;
                let user_id = current_user_id.read().await.clone();
                if user_id.is_empty() {
                    break;
                }
                if let Err(error) = summary_sync
                    .sync_foreground_convergence(
                        &user_id,
                        SyncRunContext::silent_multidevice_private_data(),
                    )
                    .await
                {
                    tracing::debug!(error = %error, "anti-entropy probe failed (best-effort)");
                }
            }
        });
        let previous = {
            let mut guard = self
                .anti_entropy_probe
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.replace(task)
        };
        if let Some(previous) = previous {
            previous.abort();
        }
    }

    pub(super) fn abort_anti_entropy_probe(&self) {
        let previous = {
            let mut guard = self
                .anti_entropy_probe
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        if let Some(previous) = previous {
            previous.abort();
        }
    }
}

/// 等到这次补同步的前台新鲜度达成（或收敛），最多 [`SYNC_READY_CAP`]。
async fn wait_until_synced(mut receiver: EventReceiver, run_id: String) {
    let ready = async {
        loop {
            match receiver.recv().await {
                Ok(SdkEvent::Sync(SyncNotify::Readiness { run, stage }))
                    if run.run_id == run_id && !matches!(stage, ReadinessStage::LocalReady) =>
                {
                    return;
                }
                Ok(_) => {}
                Err(_) => return,
            }
        }
    };
    let _ = timeout(SYNC_READY_CAP, ready).await;
}
