use std::sync::Arc;

use crate::domain::session::port::BoxFutureResult;

pub(crate) type UploadProgressCommit = Arc<dyn Fn(u32) -> BoxFutureResult + Send + Sync>;

pub(crate) struct UploadProgressWork {
    pub report: Arc<dyn Fn(u32) + Send + Sync>,
    pub finish: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
}

/// Coalesces a single upload's asynchronous projection updates and drains
/// an active write before the command publishes the terminal state.
pub(crate) trait UploadProgressWorker: Send + Sync {
    fn start(&self, commit: UploadProgressCommit) -> UploadProgressWork;
}
