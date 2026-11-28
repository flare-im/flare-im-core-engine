//! Upload-only media service adapter.

use std::sync::Arc;

use async_trait::async_trait;

use crate::domain::{UploadOptions, UploadedMedia};
use crate::error::Result;
use crate::infrastructure::platform::ports::media::{
    MediaProcessorPort, MediaServicePort, MediaUploaderPort, ProcessedMedia, UploadProgressSink,
};

/// Adapter used when a host can upload media but does not implement media
/// cache/download administration yet.
pub struct UploadOnlyMediaService {
    uploader: Arc<dyn MediaUploaderPort>,
    processor: Option<Arc<dyn MediaProcessorPort>>,
}

impl UploadOnlyMediaService {
    pub fn new(uploader: Arc<dyn MediaUploaderPort>) -> Self {
        Self {
            uploader,
            processor: None,
        }
    }

    pub fn with_processor(
        uploader: Arc<dyn MediaUploaderPort>,
        processor: Arc<dyn MediaProcessorPort>,
    ) -> Self {
        Self {
            uploader,
            processor: Some(processor),
        }
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
impl MediaServicePort for UploadOnlyMediaService {
    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        let media = match &self.processor {
            Some(processor) => {
                processor
                    .prepare_upload(media.source, options.clone())
                    .await?
            }
            None => media,
        };
        self.uploader.upload(media, options, progress).await
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/platform/adapters/media/upload_only/tests.rs"]
mod tests;
