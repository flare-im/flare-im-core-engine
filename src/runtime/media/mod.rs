pub(crate) mod cache_watch;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod transcoder;
mod transfer;
pub(crate) mod upload_progress;

use std::sync::Arc;

use crate::application::commands::{media::operations::MediaOperations, session::SessionOperation};
use crate::domain::media::port::MediaServiceAdapter;

pub(crate) fn operations(
    handler: Arc<dyn MediaServiceAdapter>,
    session: SessionOperation,
) -> MediaOperations {
    let transfers = Arc::new(transfer::UploadTransfers::new(handler.clone()));
    MediaOperations::new(
        handler,
        transfers,
        session,
        &crate::runtime::executor::PlatformClock,
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/media/tests.rs"]
mod tests;
