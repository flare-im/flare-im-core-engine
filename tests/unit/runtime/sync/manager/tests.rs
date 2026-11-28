use std::future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::timeout;

use super::SyncManager;
use crate::domain::sync::model::{SyncMode, SyncTaskResult, SyncTrigger};
use crate::events::{EventBus, ReadinessStage, SdkEvent, SyncNotify, SyncPhase};
use crate::extension::sync::{SyncContext, SyncResult, SyncTask};
use crate::infrastructure::persistence::in_memory_empty_im_provider;

struct DropSignal {
    tx: Option<oneshot::Sender<()>>,
}

impl Drop for DropSignal {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(());
        }
    }
}

struct BlockingBackgroundTask {
    started_tx: Mutex<Option<oneshot::Sender<()>>>,
    dropped_tx: Mutex<Option<oneshot::Sender<()>>>,
}

impl SyncTask for BlockingBackgroundTask {
    fn id(&self) -> &'static str {
        "blocking-bg"
    }

    fn mode(&self) -> SyncMode {
        SyncMode::Background
    }

    fn execute(
        &self,
        _ctx: SyncContext,
    ) -> Pin<Box<dyn future::Future<Output = SyncResult<SyncTaskResult>> + Send>> {
        let started_tx = self.started_tx.lock().ok().and_then(|mut tx| tx.take());
        let dropped_tx = self.dropped_tx.lock().ok().and_then(|mut tx| tx.take());
        Box::pin(async move {
            if let Some(tx) = started_tx {
                let _ = tx.send(());
            }
            let _drop_signal = DropSignal { tx: dropped_tx };
            future::pending::<()>().await;
            Ok(SyncTaskResult::ok())
        })
    }
}

struct CompletingTask {
    id: &'static str,
    mode: SyncMode,
    hits: Arc<AtomicUsize>,
}

impl SyncTask for CompletingTask {
    fn id(&self) -> &'static str {
        self.id
    }

    fn mode(&self) -> SyncMode {
        self.mode
    }

    fn execute(
        &self,
        _ctx: SyncContext,
    ) -> Pin<Box<dyn future::Future<Output = SyncResult<SyncTaskResult>> + Send>> {
        let hits = self.hits.clone();
        Box::pin(async move {
            hits.fetch_add(1, Ordering::AcqRel);
            Ok(SyncTaskResult::ok())
        })
    }
}

#[test]
fn register_domain_exposes_it_for_routing() {
    use crate::application::commands::sync::engine::domain::SyncDomain;
    use crate::domain::sync::model::{
        ApplyOutcome, ConvergencePriority, DomainCursor, DomainDelta, DomainId, DomainItem,
        DomainPhase, LaneSpec, SyncTrigger, SyncVisibility,
    };
    use std::pin::Pin;

    struct DomainA;
    impl SyncDomain for DomainA {
        fn id(&self) -> DomainId {
            DomainId::new("example.items")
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
        ) -> Pin<Box<dyn future::Future<Output = crate::Result<DomainDelta>> + Send + '_>> {
            Box::pin(async { Ok(DomainDelta::default()) })
        }
        fn apply(
            &self,
            _context: crate::application::commands::sync::engine::domain::SyncDomainContext,
            _item: &DomainItem,
        ) -> Pin<Box<dyn future::Future<Output = crate::Result<ApplyOutcome>> + Send + '_>>
        {
            Box::pin(async { Ok(ApplyOutcome::Applied) })
        }
    }

    let manager = SyncManager::new();
    assert!(manager.registered_domain_ids().is_empty());
    manager.register_domain(Arc::new(DomainA));
    assert_eq!(
        manager.registered_domain_ids(),
        vec![DomainId::new("example.items")]
    );
}

#[tokio::test]
async fn stop_sync_aborts_silent_background_tasks() {
    let manager = SyncManager::new();
    let (started_tx, started_rx) = oneshot::channel();
    let (dropped_tx, dropped_rx) = oneshot::channel();
    manager.register_task_arc(Arc::new(BlockingBackgroundTask {
        started_tx: Mutex::new(Some(started_tx)),
        dropped_tx: Mutex::new(Some(dropped_tx)),
    }));

    manager.spawn_background_tasks_by_ids(
        "u1",
        &["blocking-bg"],
        in_memory_empty_im_provider(),
        EventBus::new(),
    );

    timeout(Duration::from_millis(200), started_rx)
        .await
        .expect("background sync task should start")
        .expect("started signal should be sent");
    assert_eq!(manager.background.lock().unwrap().len(), 1);

    manager.stop_sync();

    timeout(Duration::from_millis(200), dropped_rx)
        .await
        .expect("background sync task should be aborted")
        .expect("drop signal should be sent");
    assert!(manager.background.lock().unwrap().is_empty());
}

#[tokio::test]
async fn warm_start_calibration_runs_init_and_background_with_status_events() {
    let manager = SyncManager::new();
    let init_hits = Arc::new(AtomicUsize::new(0));
    let background_hits = Arc::new(AtomicUsize::new(0));
    manager.register_task_arc(Arc::new(CompletingTask {
        id: "init-calibration",
        mode: SyncMode::Init,
        hits: init_hits.clone(),
    }));
    manager.register_task_arc(Arc::new(CompletingTask {
        id: "background-calibration",
        mode: SyncMode::Background,
        hits: background_hits.clone(),
    }));

    let bus = EventBus::new();
    let mut rx = bus.subscribe_raw();
    let run = crate::domain::sync::model::SyncRunContext::warm_start();

    manager.run_with_context("u1", run.clone(), in_memory_empty_im_provider(), bus);

    let mut events = Vec::new();
    loop {
        let event = timeout(Duration::from_millis(500), rx.recv())
            .await
            .expect("warm-start calibration should publish convergence events")
            .expect("event bus should stay open");
        let is_converged = matches!(
            &event,
            SdkEvent::Sync(SyncNotify::Readiness {
                run: event_run,
                stage: ReadinessStage::Converged,
            }) if event_run.run_id == run.run_id
        );
        events.push(event);
        if is_converged {
            break;
        }
    }

    assert_eq!(init_hits.load(Ordering::Acquire), 1);
    assert_eq!(background_hits.load(Ordering::Acquire), 1);
    assert!(events.iter().any(|event| matches!(
        event,
        SdkEvent::Sync(SyncNotify::Started { run: started })
            if started.trigger == SyncTrigger::WarmStartupCalibration
                && started.run_id == run.run_id
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        SdkEvent::Sync(SyncNotify::Finished {
            run: finished,
            phase: SyncPhase::Init,
        }) if finished.run_id == run.run_id
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        SdkEvent::Sync(SyncNotify::Finished {
            run: finished,
            phase: SyncPhase::Background,
        }) if finished.run_id == run.run_id
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        SdkEvent::Sync(SyncNotify::Readiness {
            run: readiness_run,
            stage: ReadinessStage::Converged,
        }) if readiness_run.run_id == run.run_id
    )));
}

#[tokio::test]
async fn nonblocking_catch_up_does_not_abort_current_sync_run() {
    let manager = SyncManager::new();
    let (started_tx, started_rx) = oneshot::channel();
    let (dropped_tx, dropped_rx) = oneshot::channel();
    manager.register_task_arc(Arc::new(BlockingBackgroundTask {
        started_tx: Mutex::new(Some(started_tx)),
        dropped_tx: Mutex::new(Some(dropped_tx)),
    }));

    manager.run_with_context(
        "u1",
        crate::domain::sync::model::SyncRunContext::initial_login(),
        in_memory_empty_im_provider(),
        EventBus::new(),
    );

    timeout(Duration::from_millis(200), started_rx)
        .await
        .expect("current sync should start")
        .expect("started signal should be sent");

    manager.run_nonblocking_with_context(
        "u1",
        crate::domain::sync::model::SyncRunContext::reconnect(),
        in_memory_empty_im_provider(),
        EventBus::new(),
    );

    assert!(
        timeout(Duration::from_millis(50), dropped_rx)
            .await
            .is_err(),
        "nonblocking catch-up must not abort the active sync run"
    );

    manager.stop_sync();
}
