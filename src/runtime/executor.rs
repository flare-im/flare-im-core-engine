//! Platform execution of account and device workers.

use crate::domain::session::port::{BoxFutureResult, TaskFuture, TaskHandle, TaskSpawner};
use crate::infrastructure::util::{BackgroundTask, spawn_background, spawn_background_task};

pub(crate) struct PlatformTasks;

impl TaskHandle for BackgroundTask {
    fn abort(&self) {
        Self::abort(self);
    }
}

impl TaskSpawner for PlatformTasks {
    fn spawn(&self, name: &'static str, task: BoxFutureResult) {
        spawn_background(async move {
            if let Err(error) = task.await {
                tracing::warn!(%error, task = name, "background task failed");
            }
        });
    }

    fn detach(&self, task: TaskFuture) {
        spawn_background(task);
    }

    fn track(&self, task: TaskFuture) -> Box<dyn TaskHandle> {
        Box::new(spawn_background_task(task))
    }
}
