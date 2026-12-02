use std::sync::Arc;

use tokio::sync::{Mutex, watch};

use crate::domain::media::port::{UploadProgressCommit, UploadProgressWork, UploadProgressWorker};
use crate::domain::session::port::TaskSpawner;
use crate::events::EventBus;
use crate::runtime::executor::PlatformTasks;

/// One pending progress value per upload, updated independently of storage latency.
pub(crate) struct ProgressWorker(pub EventBus);

#[derive(Clone, Copy)]
struct Progress {
    percent: u32,
    closed: bool,
}

impl UploadProgressWorker for ProgressWorker {
    fn start(&self, commit: UploadProgressCommit) -> UploadProgressWork {
        let (updates, mut pending) = watch::channel(Progress {
            percent: 0,
            closed: false,
        });
        let active_write = Arc::new(Mutex::new(()));
        let writer = active_write.clone();
        let lifetime = self.0.lifetime().clone();
        PlatformTasks.detach(Box::pin(async move {
            lifetime
                .until_retired(async move {
                    while pending.changed().await.is_ok() {
                        let _active = writer.lock().await;
                        let next = *pending.borrow_and_update();
                        if next.closed {
                            break;
                        }
                        if let Err(error) = commit(next.percent).await {
                            tracing::debug!(%error, "upload progress projection failed");
                        }
                    }
                })
                .await;
        }));

        let report_updates = updates.clone();
        let report = Arc::new(move |percent| {
            report_updates.send_if_modified(|state| {
                if state.closed || !progress_worth_persisting(state.percent, percent) {
                    return false;
                }
                state.percent = percent;
                true
            });
        });
        let finish = Box::pin(async move {
            let _active = active_write.lock().await;
            updates.send_modify(|state| state.closed = true);
        });
        UploadProgressWork { report, finish }
    }
}

/// Persist on meaningful changes and always admit the last two progress states.
fn progress_worth_persisting(last: u32, next: u32) -> bool {
    const MIN_STEP: u32 = 5;
    next > last && (next >= 99 || next >= last.saturating_add(MIN_STEP))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../tests/unit/runtime/media/upload_progress/tests.rs"]
mod tests;
