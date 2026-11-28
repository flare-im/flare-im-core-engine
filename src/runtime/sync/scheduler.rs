//! 注意力优先级调度器（核心策略）：收敛顺序跟随用户注意力从"眼睛所在处"向外扩散。
//! P0 前台会话 > P1 可见列表窗口 > P2 近期活跃 > P3 长尾/维护——取代扁平轮询 + 周期前台轮询。
//!
//! 本模块是**领域无关**的调度策略 + 有界优先队列（同步、可单测）。客户端只上报视口（[AttentionState]），
//! **打分归 core**。异步 drain worker（真正调 [super::SyncDomain] 的 pull/apply）在全局流 B 落地喂数据后接上。

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use crate::domain::sync::model::{AttentionState, ConvergencePriority, ConvergenceTarget};

/// 线程安全的共享注意力：引擎持有一份，客户端经视口 API 更新，收敛任务快照读取。
/// `Clone` 为浅拷贝（共享同一 `Arc`），随处传递不复制状态。
#[derive(Clone, Default)]
pub struct AttentionRegistry {
    inner: Arc<RwLock<AttentionState>>,
}

impl AttentionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, AttentionState> {
        self.inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 打开会话时间线（前台）。
    pub fn open_timeline(&self, conversation_id: impl Into<String>) {
        self.write().open_timeline(conversation_id);
    }

    /// 关闭会话时间线。
    pub fn close_timeline(&self, conversation_id: &str) {
        self.write().close_timeline(conversation_id);
    }

    /// 设置可见会话列表窗口。
    pub fn set_visible<I, S>(&self, conversation_ids: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.write().set_visible(conversation_ids);
    }

    /// 标记近期活跃会话。
    pub fn mark_recent(&self, conversation_id: impl Into<String>) {
        self.write().mark_recent(conversation_id);
    }

    /// I9：更新应用前后台状态（后台收敛降配）。
    pub fn set_app_in_background(&self, in_background: bool) {
        self.write().set_app_in_background(in_background);
    }

    /// 取当前注意力快照（用于播种一次收敛的调度器）。
    pub fn snapshot(&self) -> AttentionState {
        self.inner
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }
}

/// 有界注意力优先级调度器：去重的待收敛目标集 + 按当前注意力弹出最高优先项 + 背压。
pub struct ConvergenceScheduler {
    attention: AttentionState,
    pending: HashSet<ConvergenceTarget>,
    max_pending: usize,
}

impl ConvergenceScheduler {
    /// `max_pending` 为待收敛目标上限（背压边界，防止长尾无界堆积）。
    pub fn new(max_pending: usize) -> Self {
        Self {
            attention: AttentionState::default(),
            pending: HashSet::new(),
            max_pending: max_pending.max(1),
        }
    }

    /// 用注意力快照播种（引擎共享注意力 → 本次收敛的优先级）。
    pub fn with_attention(max_pending: usize, attention: AttentionState) -> Self {
        Self {
            attention,
            pending: HashSet::new(),
            max_pending: max_pending.max(1),
        }
    }

    pub fn attention_mut(&mut self) -> &mut AttentionState {
        &mut self.attention
    }

    pub fn attention(&self) -> &AttentionState {
        &self.attention
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// 入队一个待收敛目标（去重）。满时按背压规则：仅当新目标优先级严格高于当前最差项时，
    /// 逐出最差项接纳新目标；否则拒绝（返回 false）——高优先永远挤掉低优先，绝不无界堆积。
    pub fn enqueue(&mut self, target: ConvergenceTarget) -> bool {
        if self.pending.contains(&target) {
            return true;
        }
        if self.pending.len() < self.max_pending {
            self.pending.insert(target);
            return true;
        }
        let new_priority = self.attention.priority_for(&target);
        let Some((worst, worst_priority)) = self.worst_pending() else {
            self.pending.insert(target);
            return true;
        };
        // Ord: P0 < P3，值越小优先级越高。new 优先级更高 = new_priority < worst_priority。
        if new_priority < worst_priority {
            self.pending.remove(&worst);
            self.pending.insert(target);
            true
        } else {
            false
        }
    }

    /// 弹出当前注意力下优先级最高（P0 优先）的待收敛目标。
    pub fn pop_next(&mut self) -> Option<ConvergenceTarget> {
        let best = self
            .pending
            .iter()
            .min_by(|a, b| {
                self.attention
                    .priority_for(a)
                    .cmp(&self.attention.priority_for(b))
            })
            .cloned()?;
        self.pending.remove(&best);
        Some(best)
    }

    /// 当前待收敛项里优先级最低（最该被背压逐出）的一项。
    fn worst_pending(&self) -> Option<(ConvergenceTarget, ConvergencePriority)> {
        self.pending
            .iter()
            .map(|t| (t.clone(), self.attention.priority_for(t)))
            .max_by(|a, b| a.1.cmp(&b.1))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/sync/scheduler/tests.rs"]
mod tests;
