use async_trait::async_trait;

use crate::domain::media::port::{ImageVariants, MediaTranscoder, UploadInput};
use crate::error::Result;

/// Decodes and encodes pictures on the blocking pool, off the session's tasks.
pub(crate) struct BlockingImageTranscoder;

#[async_trait]
impl MediaTranscoder for BlockingImageTranscoder {
    async fn image_variants(
        &self,
        source: &UploadInput,
        send_original: bool,
    ) -> Result<Option<ImageVariants>> {
        let source = source.clone();
        crate::runtime::executor::run_blocking(move || {
            Ok(
                crate::infrastructure::platform::media::image_variants::image_variants(
                    &source,
                    send_original,
                ),
            )
        })
        .await
    }
}
