use super::*;
use crate::domain::sync::model::{
    ConvergencePriority, DomainCursor, DomainDelta, DomainPhase, LaneSpec, SyncTrigger,
    SyncVisibility,
};
use crate::error::Result;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

/// 玩具领域：记录被应用的 seq；seq 为 0 视为"目标不可用"→ Deferred，验证缺口汇总。
struct ToyDomain {
    id: DomainId,
    applied: Arc<Mutex<Vec<u64>>>,
}

impl SyncDomain for ToyDomain {
    fn id(&self) -> DomainId {
        self.id.clone()
    }
    fn lane(&self) -> LaneSpec {
        LaneSpec {
            phase: DomainPhase::Ambient,
            priority: ConvergencePriority::P3Ambient,
            visibility: SyncVisibility::Silent,
            trigger: SyncTrigger::BackgroundMaintenance,
        }
    }
    fn pull(
        &self,
        _context: crate::application::commands::sync::engine::domain::SyncDomainContext,
        _since: DomainCursor,
    ) -> Pin<Box<dyn Future<Output = Result<DomainDelta>> + Send + '_>> {
        Box::pin(async { Ok(DomainDelta::default()) })
    }
    fn apply(
        &self,
        _context: crate::application::commands::sync::engine::domain::SyncDomainContext,
        item: &DomainItem,
    ) -> Pin<Box<dyn Future<Output = Result<ApplyOutcome>> + Send + '_>> {
        let applied = self.applied.clone();
        let seq = item.entity_seq;
        Box::pin(async move {
            if seq == 0 {
                return Ok(ApplyOutcome::Deferred);
            }
            applied.lock().unwrap().push(seq);
            Ok(ApplyOutcome::Applied)
        })
    }
}

fn item(entity_seq: u64) -> DomainItem {
    DomainItem {
        entity_seq,
        payload: Vec::new(),
    }
}

fn global_item(global_seq: u64, domain_id: &str, entity_seq: u64) -> GlobalDomainItem {
    GlobalDomainItem {
        global_seq,
        domain_id: DomainId::new(domain_id),
        item: item(entity_seq),
    }
}

#[tokio::test]
async fn routes_items_to_registered_domain_in_seq_order() {
    let applied = Arc::new(Mutex::new(Vec::new()));
    let mut registry = SyncDomainRegistry::new();
    registry.register(Arc::new(ToyDomain {
        id: DomainId::new("example.items"),
        applied: applied.clone(),
    }));

    // 乱序投喂，路由应按 entity_seq 升序应用。
    let report = registry
        .route(
            &DomainId::new("example.items"),
            &[item(3), item(1), item(0), item(2)],
        )
        .await;

    assert_eq!(*applied.lock().unwrap(), vec![1, 2, 3]);
    assert_eq!(report.applied, 3);
    assert_eq!(report.deferred_seqs, vec![0]); // seq 0 → Deferred（缺口）
    assert_eq!(report.unrouted, 0);
}

#[tokio::test]
async fn unregistered_domain_is_unrouted_not_error() {
    let registry = SyncDomainRegistry::new();
    let report = registry
        .route(&DomainId::new("biz.unknown"), &[item(1), item(2)])
        .await;
    assert_eq!(report.unrouted, 2);
    assert_eq!(report.applied, 0);
}

#[test]
fn register_same_id_replaces_single_clean_path() {
    let mut registry = SyncDomainRegistry::new();
    let a = Arc::new(ToyDomain {
        id: DomainId::new("im.messages"),
        applied: Arc::new(Mutex::new(Vec::new())),
    });
    let b = Arc::new(ToyDomain {
        id: DomainId::new("im.messages"),
        applied: Arc::new(Mutex::new(Vec::new())),
    });
    registry.register(a);
    registry.register(b);
    assert_eq!(registry.len(), 1);
    assert!(registry.contains(&DomainId::new("im.messages")));
}

#[tokio::test]
async fn routes_global_stream_by_domain_and_entity_order() {
    let messages = Arc::new(Mutex::new(Vec::new()));
    let conversations = Arc::new(Mutex::new(Vec::new()));
    let mut registry = SyncDomainRegistry::new();
    registry.register(Arc::new(ToyDomain {
        id: DomainId::new("im.messages"),
        applied: messages.clone(),
    }));
    registry.register(Arc::new(ToyDomain {
        id: DomainId::new("im.conversations"),
        applied: conversations.clone(),
    }));

    let report = registry
        .route_global_stream(
            0,
            &[
                global_item(3, "im.messages", 2),
                global_item(1, "im.conversations", 7),
                global_item(2, "im.messages", 1),
            ],
        )
        .await;

    assert_eq!(*messages.lock().unwrap(), vec![1, 2]);
    assert_eq!(*conversations.lock().unwrap(), vec![7]);
    assert_eq!(report.highest_global_seq, 3);
    assert_eq!(
        report.safe_global_seq, 3,
        "contiguous fully-applied stream advances safe watermark to highest"
    );
    assert!(report.missing_global_seqs.is_empty());
    assert_eq!(
        report
            .domains
            .get(&DomainId::new("im.messages"))
            .map(|r| r.applied),
        Some(2)
    );
}

#[tokio::test]
async fn global_stream_reports_global_gaps_without_blocking_known_domains() {
    let applied = Arc::new(Mutex::new(Vec::new()));
    let mut registry = SyncDomainRegistry::new();
    registry.register(Arc::new(ToyDomain {
        id: DomainId::new("im.messages"),
        applied: applied.clone(),
    }));

    let report = registry
        .route_global_stream(
            0,
            &[
                global_item(1, "im.messages", 1),
                global_item(3, "biz.unknown", 1),
            ],
        )
        .await;

    assert_eq!(*applied.lock().unwrap(), vec![1]);
    assert_eq!(report.highest_global_seq, 3);
    assert_eq!(
        report.safe_global_seq, 1,
        "global cursor must stop at the contiguous point before the gap"
    );
    assert_eq!(report.missing_global_seqs, vec![2]);
    assert_eq!(
        report
            .domains
            .get(&DomainId::new("biz.unknown"))
            .map(|r| r.unrouted),
        Some(1)
    );
}

#[tokio::test]
async fn safe_global_seq_stops_before_deferred_item_of_registered_domain() {
    // I3：已注册领域应用失败（Deferred）的项必须挡住全局游标——越过它=永久丢失该增量。
    let applied = Arc::new(Mutex::new(Vec::new()));
    let mut registry = SyncDomainRegistry::new();
    registry.register(Arc::new(ToyDomain {
        id: DomainId::new("im.messages"),
        applied: applied.clone(),
    }));

    let report = registry
        .route_global_stream(
            0,
            &[
                global_item(1, "im.messages", 5),
                global_item(2, "im.messages", 0), // entity_seq 0 → ToyDomain Deferred
                global_item(3, "im.messages", 7),
            ],
        )
        .await;

    assert_eq!(*applied.lock().unwrap(), vec![5, 7]);
    assert_eq!(report.highest_global_seq, 3);
    assert_eq!(
        report.safe_global_seq, 1,
        "deferred item must block the safe watermark so it gets replayed"
    );
}

#[tokio::test]
async fn safe_global_seq_skips_unrouted_domains_without_blocking() {
    // 未注册领域不阻塞全局游标：该领域接入后由自身 domain cursor 补历史。
    let applied = Arc::new(Mutex::new(Vec::new()));
    let mut registry = SyncDomainRegistry::new();
    registry.register(Arc::new(ToyDomain {
        id: DomainId::new("im.messages"),
        applied: applied.clone(),
    }));

    let report = registry
        .route_global_stream(
            0,
            &[
                global_item(1, "im.messages", 1),
                global_item(2, "biz.unknown", 9),
                global_item(3, "im.messages", 2),
            ],
        )
        .await;

    assert_eq!(*applied.lock().unwrap(), vec![1, 2]);
    assert_eq!(
        report.safe_global_seq, 3,
        "unrouted domain must not block the safe watermark"
    );
}

#[tokio::test]
async fn safe_global_seq_makes_gap_truncation_harmless() {
    // I3：缺口报告截断（>128）时，safe 水位仍停在连续前缀——重拉自动重检全部缺口。
    let applied = Arc::new(Mutex::new(Vec::new()));
    let mut registry = SyncDomainRegistry::new();
    registry.register(Arc::new(ToyDomain {
        id: DomainId::new("im.messages"),
        applied: applied.clone(),
    }));

    // 1 之后直接跳到 200：缺口 2..=199（198 个 > 128 上限触发截断）。
    let report = registry
        .route_global_stream(
            0,
            &[
                global_item(1, "im.messages", 1),
                global_item(200, "im.messages", 2),
            ],
        )
        .await;

    assert!(report.missing_global_seqs_truncated);
    assert_eq!(
        report.safe_global_seq, 1,
        "cursor stays at contiguous prefix; truncated gaps are re-detected on next pull"
    );
}
