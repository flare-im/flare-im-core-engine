use super::*;

use crate::domain::content::model::message_elem::ImageElem;
use crate::domain::media::ImageVariantMode;

impl MessageSendUseCase {
    /// Uploads a picked picture. A thumbnail the host made goes up as given after the picture;
    /// otherwise the core makes the variants, and a picture it cannot make them for is its own
    /// thumbnail.
    pub(super) async fn upload_picture(
        &self,
        image: &mut ImageElem,
        source: UploadInput,
        host_thumbnail: Option<UploadInput>,
        send_original: bool,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<()> {
        let variants = match host_thumbnail {
            None => {
                self.image_variants(&source, ImageVariantMode::Single { send_original })
                    .await
            }
            Some(_) => None,
        };
        if let Some(variants) = variants {
            return self
                .upload_image_variants(image, source, variants, on_progress)
                .await;
        }
        let uploaded = self
            .upload_media_source(source, on_progress.clone())
            .await?;
        image.source = uploaded_image(&uploaded, image.source.as_ref());
        image.thumbnail = match host_thumbnail {
            Some(thumb) => {
                let uploaded_thumb = self.upload_media_source(thumb, on_progress).await?;
                uploaded_image(&uploaded_thumb, image.thumbnail.as_ref())
            }
            None => image.source.clone(),
        };
        Ok(())
    }

    /// The variants of a picture about to go out, or `None` to send it as is: no transcoder here,
    /// a picture this platform does not decode, or a transcoder failure, which never fails a send.
    pub(super) async fn image_variants(
        &self,
        source: &UploadInput,
        mode: ImageVariantMode,
    ) -> Option<ImageVariants> {
        let transcoder = self.transcoder.as_ref()?;
        let result = match mode {
            ImageVariantMode::Single { send_original } => {
                transcoder.image_variants(source, send_original).await
            }
            ImageVariantMode::Group { send_original } => {
                transcoder
                    .image_group_item_variants(source, send_original)
                    .await
            }
        };
        match result {
            Ok(variants) => variants,
            Err(error) => {
                tracing::warn!(%error, "picture variants failed; the picture goes as is");
                None
            }
        }
    }

    /// Uploads the thumbnail first, then the picture (compressed, or the file as given), and
    /// describes both in `image`. Progress covers both, weighed by size.
    async fn upload_image_variants(
        &self,
        image: &mut ImageElem,
        source: UploadInput,
        variants: ImageVariants,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<()> {
        let ImageVariants {
            width,
            height,
            blurhash,
            thumbnail,
            original,
        } = variants;
        let given_size = image
            .source
            .as_ref()
            .map_or(0, |info| u64::try_from(info.size).unwrap_or(0));
        let thumbnail_size = thumbnail
            .as_ref()
            .map_or(0, |encoded| byte_len(&encoded.bytes));
        let original_size = original
            .as_ref()
            .map_or(given_size, |encoded| byte_len(&encoded.bytes))
            .max(1);
        let total = thumbnail_size + original_size;
        let part = |offset: u64, size: u64| {
            on_progress
                .clone()
                .map(|callback| part_progress(callback, offset, size, total))
        };
        let name = picture_name(&source);
        let thumbnail = match thumbnail {
            Some(encoded) => Some(
                self.upload_jpeg(
                    encoded,
                    format!("{name}-thumb.jpg"),
                    part(0, thumbnail_size),
                )
                .await?,
            ),
            None => None,
        };
        let rest = part(thumbnail_size, original_size);
        let uploaded = match original {
            Some(encoded) => {
                self.upload_jpeg(encoded, format!("{name}.jpg"), rest)
                    .await?
                    .0
            }
            None => self.upload_media_source(source, rest).await?,
        };
        let describe = |uploaded: &UploadedMedia, width: u32, height: u32| {
            uploaded_image(uploaded, None).map(|mut info| {
                info.width = i32::try_from(width).unwrap_or(0);
                info.height = i32::try_from(height).unwrap_or(0);
                info.blurhash = blurhash.clone();
                info
            })
        };
        image.source = describe(&uploaded, width, height);
        image.thumbnail = match thumbnail {
            Some((uploaded, width, height)) => describe(&uploaded, width, height),
            None => image.source.clone(),
        };
        Ok(())
    }

    async fn upload_jpeg(
        &self,
        encoded: EncodedImage,
        file_name: String,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<(UploadedMedia, u32, u32)> {
        let metadata = MediaMetadata {
            file_name,
            mime_type: "image/jpeg".to_string(),
            size: byte_len(&encoded.bytes),
            width: Some(encoded.width),
            height: Some(encoded.height),
            ..Default::default()
        };
        let media = ProcessedMedia {
            source: UploadInput::bytes(String::new(), metadata.clone()),
            metadata,
            payload: Some(encoded.bytes),
        };
        let uploaded = self.upload_processed(media, on_progress).await?;
        Ok((uploaded, encoded.width, encoded.height))
    }
}

fn byte_len(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

/// The picked file's name without its extension, for the uploaded JPEGs.
fn picture_name(source: &UploadInput) -> String {
    matches!(source.kind, UploadInputKind::Path)
        .then(|| std::path::Path::new(&source.locator).file_stem())
        .flatten()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.trim().is_empty())
        .unwrap_or("image")
        .to_string()
}
