use async_trait::async_trait;

use crate::domain::media::ImageVariantMode;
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
        self.make_variants(source, ImageVariantMode::Single { send_original })
            .await
    }

    async fn image_group_item_variants(
        &self,
        source: &UploadInput,
        send_original: bool,
    ) -> Result<Option<ImageVariants>> {
        self.make_variants(source, ImageVariantMode::Group { send_original })
            .await
    }
}

impl BlockingImageTranscoder {
    async fn make_variants(
        &self,
        source: &UploadInput,
        mode: ImageVariantMode,
    ) -> Result<Option<ImageVariants>> {
        let source = source.clone();
        crate::runtime::executor::run_blocking(move || {
            Ok(
                crate::infrastructure::platform::media::image_variants::image_variants(
                    &source, mode,
                ),
            )
        })
        .await
    }
}
