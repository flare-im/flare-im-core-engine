//! 收敛 drain worker：按注意力优先级顺序排空 [ConvergenceScheduler]，逐个执行实际收敛。
//! 收敛动作由 application 注入的 [ConvergeTarget] 提供（如调 `SessionSyncRunner` 对单会话补齐）。
//!
//! 优先级顺序排空 = 前台/可见会话先补齐（秒展示）；有界并发为后续优化（当前顺序执行，正确优先）。

use std::future::Future;
use std::pin::Pin;

use futures::stream::{self, StreamExt};

use crate::error::Result;

use super::scheduler::ConvergenceScheduler;
use crate::domain::sync::model::ConvergenceTarget;

/// 对单个收敛目标执行实际"拉取+应用"。由 application 实现（降级路径下委托单会话同步）。
pub trait ConvergeTarget: Send + Sync {
    fn converge<'a>(
        &'a self,
        target: ConvergenceTarget,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;
}

/// 一次排空的结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrainReport {
    pub converged: usize,
    pub failed: usize,
}

pub struct ConvergenceDriver;

impl ConvergenceDriver {
    /// 按当前注意力顺序导出并清空所有待收敛目标。
    /// 批量收敛路径先用它固定优先级顺序，再按有界批大小发送请求。
    pub fn drain_ordered_targets(scheduler: &mut ConvergenceScheduler) -> Vec<ConvergenceTarget> {
        let mut targets = Vec::new();
        while let Some(target) = scheduler.pop_next() {
            targets.push(target);
        }
        targets
    }

    /// 按优先级顺序排空调度器，`max_concurrency` 有界并发执行收敛（`1`=严格顺序）。
    /// 先按注意力优先级弹出全部目标（前台/可见在前），再有界并发发起——高优先先启动，
    /// 且不让长尾无界并发压垮网络/渲染。失败记数不中断其余目标。
    pub async fn drain(
        scheduler: &mut ConvergenceScheduler,
        converger: &dyn ConvergeTarget,
        max_concurrency: usize,
    ) -> DrainReport {
        let targets = Self::drain_ordered_targets(scheduler);
        if targets.is_empty() {
            return DrainReport::default();
        }

        let outcomes = stream::iter(targets.into_iter().map(|target| async move {
            let result = converger.converge(target.clone()).await;
            (target, result)
        }))
        .buffer_unordered(max_concurrency.max(1))
        .collect::<Vec<_>>()
        .await;

        let mut report = DrainReport::default();
        for (target, result) in outcomes {
            match result {
                Ok(()) => report.converged += 1,
                Err(error) => {
                    report.failed += 1;
                    tracing::warn!(?target, error = %error, "收敛目标失败，继续其余目标");
                }
            }
        }
        report
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/sync/driver/tests.rs"]
mod tests;
