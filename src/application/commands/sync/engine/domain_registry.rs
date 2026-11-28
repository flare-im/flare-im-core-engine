//! 领域路由与注册表：`DomainStreamRouter` 的核心。把（未来来自设备全局同步点的）多路复用增量
//! 按 [DomainId] 路由到已注册的 [SyncDomain]，按 `entity_seq` 有序应用，并汇总缺口（Deferred）供修复。
//!
//! 注册在 builder 期完成（不可变后），路由热路径**无锁**（性能红线）。`im.messages`/`im.conversations`
//! 为内置领域；`example.items` 等任意业务领域实现 [SyncDomain] 注册即接入，
//! 白拿冷启/热启/重连/追赶/优先级/缺口修复——core 不认识其业务规则。

use std::collections::HashMap;
use std::sync::Arc;

use super::domain::{SyncDomain, SyncDomainContext};
use crate::domain::sync::model::{ApplyOutcome, DomainId, DomainItem};

const MAX_REPORTED_GLOBAL_GAPS: usize = 128;

/// 一次路由的结果汇总：应用/陈旧忽略计数 + 需重放的 `entity_seq`（缺口）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteReport {
    pub applied: usize,
    pub ignored_stale: usize,
    /// 目标暂不可用被推迟的 entity_seq（乱序/缺口），供缺口修复重放。
    pub deferred_seqs: Vec<u64>,
    /// 收到但无对应注册领域的 items 数（诊断用；不阻断其余领域）。
    pub unrouted: usize,
}

#[derive(Clone, Debug)]
pub struct GlobalDomainItem {
    pub global_seq: u64,
    pub domain_id: DomainId,
    pub item: DomainItem,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalStreamRouteReport {
    pub domains: HashMap<DomainId, RouteReport>,
    pub highest_global_seq: u64,
    /// 设备全局游标**唯一允许推进到**的水位（I1/I3 契约）：连续、且已注册领域全部应用成功的
    /// 前缀（未注册领域不阻塞——其接入后由自身 domain cursor 管辖）。缺口/Deferred 之后的
    /// 增量即使已应用也不计入——游标停在这里，`missing_global_seqs` 截断因此无害：
    /// 下次从 safe 水位重拉会重新检出全部缺口，绝不静默丢失。
    pub safe_global_seq: u64,
    pub missing_global_seqs: Vec<u64>,
    pub missing_global_seqs_truncated: bool,
}

/// 领域注册表：builder 期注册，运行期只读路由。
#[derive(Default)]
pub struct SyncDomainRegistry {
    domains: HashMap<DomainId, Arc<dyn SyncDomain>>,
}

impl SyncDomainRegistry {
    pub fn new() -> Self {
        Self {
            domains: HashMap::new(),
        }
    }

    /// 注册一个领域（builder 期）。同 id 覆盖——一条干净路径，无并存。
    pub fn register(&mut self, domain: Arc<dyn SyncDomain>) {
        self.domains.insert(domain.id(), domain);
    }

    pub fn get(&self, id: &DomainId) -> Option<Arc<dyn SyncDomain>> {
        self.domains.get(id).cloned()
    }

    pub fn contains(&self, id: &DomainId) -> bool {
        self.domains.contains_key(id)
    }

    pub fn ids(&self) -> Vec<DomainId> {
        self.domains.keys().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.domains.len()
    }

    pub fn is_empty(&self) -> bool {
        self.domains.is_empty()
    }

    /// 路由一批同领域增量：按 `entity_seq` 升序应用到该领域，汇总结果。
    /// 未注册领域整批记为 `unrouted`（不阻断——多路复用流里其它领域照常处理）。
    pub async fn route(&self, domain_id: &DomainId, items: &[DomainItem]) -> RouteReport {
        self.route_with_context(SyncDomainContext::detached(), domain_id, items)
            .await
    }

    /// 带运行期上下文的领域路由。内置领域可通过 context 复用 store/bus/user；
    /// 纯业务领域和测试领域可忽略该参数。
    pub async fn route_with_context(
        &self,
        context: SyncDomainContext,
        domain_id: &DomainId,
        items: &[DomainItem],
    ) -> RouteReport {
        let Some(domain) = self.get(domain_id) else {
            return RouteReport {
                unrouted: items.len(),
                ..Default::default()
            };
        };
        // 统一按 entity_seq 有序应用（缺口检测/LWW 依赖单调序）。
        let mut ordered: Vec<&DomainItem> = items.iter().collect();
        ordered.sort_by_key(|item| item.entity_seq);

        let mut report = RouteReport::default();
        for item in ordered {
            match domain.apply(context.clone(), item).await {
                Ok(ApplyOutcome::Applied) => report.applied += 1,
                Ok(ApplyOutcome::IgnoredStale) => report.ignored_stale += 1,
                Ok(ApplyOutcome::Deferred) => report.deferred_seqs.push(item.entity_seq),
                Err(error) => {
                    tracing::warn!(
                        domain = %domain_id.as_str(),
                        entity_seq = item.entity_seq,
                        error = %error,
                        "领域增量应用失败，记为待重放缺口"
                    );
                    report.deferred_seqs.push(item.entity_seq);
                }
            }
        }
        report
    }

    /// 路由一批全局增量流 item：先按 `global_seq` 检测设备级缺口，再按 `domain_id`
    /// 多路复用到领域路由器；每个领域内部仍按 `entity_seq` 升序应用。
    pub async fn route_global_stream(
        &self,
        since_global_seq: u64,
        items: &[GlobalDomainItem],
    ) -> GlobalStreamRouteReport {
        self.route_global_stream_with_context(
            SyncDomainContext::detached(),
            since_global_seq,
            items,
        )
        .await
    }

    /// 带运行期上下文的全局流路由。
    pub async fn route_global_stream_with_context(
        &self,
        context: SyncDomainContext,
        since_global_seq: u64,
        items: &[GlobalDomainItem],
    ) -> GlobalStreamRouteReport {
        let mut ordered: Vec<&GlobalDomainItem> = items
            .iter()
            .filter(|item| item.global_seq > since_global_seq)
            .collect();
        ordered.sort_by_key(|item| item.global_seq);

        let mut report = GlobalStreamRouteReport {
            highest_global_seq: since_global_seq,
            safe_global_seq: since_global_seq,
            ..Default::default()
        };
        let mut expected_global_seq = since_global_seq.saturating_add(1);
        let mut by_domain: HashMap<DomainId, Vec<DomainItem>> = HashMap::new();

        for item in &ordered {
            if item.global_seq > expected_global_seq {
                Self::record_global_gap(
                    &mut report,
                    expected_global_seq,
                    item.global_seq.saturating_sub(1),
                );
            }

            expected_global_seq = item.global_seq.saturating_add(1);
            report.highest_global_seq = report.highest_global_seq.max(item.global_seq);
            by_domain
                .entry(item.domain_id.clone())
                .or_default()
                .push(item.item.clone());
        }

        for (domain_id, domain_items) in by_domain {
            let domain_report = self
                .route_with_context(context.clone(), &domain_id, &domain_items)
                .await;
            report.domains.insert(domain_id, domain_report);
        }

        // safe 水位 = 连续前缀 ∩ 应用成功前缀：遇缺口或已注册领域的 Deferred 即停；
        // 未注册领域（unrouted）不阻塞。游标推进以此为唯一依据（I1 顺序契约的全局流版）。
        let mut safe_global_seq = since_global_seq;
        let mut expected = since_global_seq.saturating_add(1);
        for item in &ordered {
            if item.global_seq != expected {
                break;
            }
            let deferred = report
                .domains
                .get(&item.domain_id)
                .map(|domain_report| domain_report.deferred_seqs.contains(&item.item.entity_seq))
                .unwrap_or(false);
            if deferred {
                break;
            }
            safe_global_seq = item.global_seq;
            expected = expected.saturating_add(1);
        }
        report.safe_global_seq = safe_global_seq;

        report
    }

    fn record_global_gap(report: &mut GlobalStreamRouteReport, start: u64, end: u64) {
        for seq in start..=end {
            if report.missing_global_seqs.len() >= MAX_REPORTED_GLOBAL_GAPS {
                report.missing_global_seqs_truncated = true;
                return;
            }
            report.missing_global_seqs.push(seq);
        }
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/sync/engine/domain_registry/tests.rs"]
mod tests;
