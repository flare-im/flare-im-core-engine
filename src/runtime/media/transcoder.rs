use async_trait::async_trait;

use crate::domain::media::ImageVariantMode;
use crate::domain::media::port::{
    CopyImageSource, EncodedImage, ImageVariants, MediaTranscoder, UploadInput,
};
use crate::error::Result;

/// Decodes and encodes pictures on the blocking pool, off the session's tasks.
pub(crate) struct BlockingImageTranscoder;

#[async_trait]
impl MediaTranscoder for BlockingImageTranscoder {
    async fn image_to_png(
        &self,
        source: CopyImageSource<'_>,
        max_edge: Option<u32>,
    ) -> Result<Option<EncodedImage>> {
        let CopyImageSource::Local(source) = source else {
            return Err(crate::domain::media::port::unsupported_media_operation(
                "flare.media.image_copy_unavailable",
            ));
        };
        crate::runtime::executor::run_blocking(move || {
            Ok(
                crate::infrastructure::platform::media::image_variants::image_to_png(
                    &source, max_edge,
                ),
            )
        })
        .await
    }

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
