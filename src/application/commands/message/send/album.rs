use super::media_upload::image_source;
use super::*;
use crate::domain::content::model::message_elem::{ImageGroupElem, ImageGroupThumbnailElem};
use crate::domain::media::ImageVariantMode;

impl MessageSendUseCase {
    /// Freeze the choice of bytes in the upload intent. A retry, including after restarting a
    /// browser with a different encoder, reads that same source without invoking the transcoder.
    pub(super) async fn prepare_album(
        &self,
        local: &mut MessageLocalState,
        group: &mut ImageGroupElem,
    ) {
        let mut prepared = Vec::new();
        for (index, image) in group.images.iter_mut().enumerate() {
            let Some(source) = image_source(&local.pending_uploads, image) else {
                continue;
            };
            let Some(input) = source.upload_source() else {
                continue;
            };
            let send_original = local.send_original || image.animated;
            if let Some(variants) = self
                .image_variants(&input, ImageVariantMode::Group { send_original })
                .await
            {
                image.width = i32::try_from(variants.width).unwrap_or(image.width);
                image.height = i32::try_from(variants.height).unwrap_or(image.height);
                if !variants.blurhash.is_empty() {
                    image.blurhash = variants.blurhash;
                }
                if let Some(jpeg) = variants.thumbnail.filter(|_| !send_original)
                    && let Ok(image_index) = u32::try_from(index)
                {
                    let mut thumbnail = image.clone();
                    prepared.push(album_jpeg(&mut thumbnail, jpeg));
                    group.thumbnails.push(ImageGroupThumbnailElem {
                        image_index,
                        thumbnail,
                    });
                }
                if let Some(jpeg) = variants.original.filter(|_| !send_original) {
                    prepared.push(album_jpeg(image, jpeg));
                    continue;
                }
            }
            if !prepared.contains(source) {
                prepared.push(source.clone());
            }
        }
        if !prepared.is_empty() {
            local.pending_uploads = prepared;
        }
    }

    pub(super) async fn upload_image_group(
        &self,
        pending: &[MediaSource],
        group: &mut ImageGroupElem,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<bool> {
        let parts = group
            .images
            .iter_mut()
            .chain(
                group
                    .thumbnails
                    .iter_mut()
                    .map(|entry| &mut entry.thumbnail),
            )
            .filter_map(|image| {
                let source = image_source(pending, image)?;
                let size = u64::try_from(image.size).unwrap_or_default().max(1);
                Some((image, source, size))
            })
            .collect::<Vec<_>>();
        let total = parts
            .iter()
            .fold(0u64, |bytes, part| bytes.saturating_add(part.2));
        let mut offset = 0u64;
        for (image, source, size) in parts {
            let progress = on_progress
                .clone()
                .map(|callback| part_progress(callback, offset, size, total));
            let input = source.upload_source().ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::InvalidParameter, "missing local album picture")
            })?;
            // A browser blob has no inline header. Its uploader needs the picker's length.
            let input = if matches!(input.kind, UploadInputKind::Blob) {
                input.with_metadata(MediaMetadata {
                    file_name: default_file_name_for_mime(&image.mime_type).to_string(),
                    mime_type: image.mime_type.clone(),
                    size: u64::try_from(image.size).unwrap_or_default(),
                    ..Default::default()
                })
            } else {
                input
            };
            let uploaded = self.upload_media_source(input, progress).await?;
            let mut remote = uploaded_image(&uploaded, Some(image)).ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::InvalidParameter, "missing uploaded image id")
            })?;
            remote.blurhash = std::mem::take(&mut image.blurhash);
            remote.animated |= image.animated;
            *image = remote;
            offset = offset.saturating_add(size);
        }
        Ok(offset != 0)
    }
}

/// Reuse the inline source already persisted by the outbox. Only the local preview names it,
/// and the upload replaces the whole descriptor before encoding the outgoing message.
fn album_jpeg(image: &mut ImageInfoElem, jpeg: EncodedImage) -> MediaSource {
    image.size = i64::try_from(jpeg.bytes.len()).unwrap_or_default();
    image.width = i32::try_from(jpeg.width).unwrap_or_default();
    image.height = i32::try_from(jpeg.height).unwrap_or_default();
    image.mime_type = "image/jpeg".into();
    image.format = ImageFormat::Jpeg;
    image.url = format!("data:image/jpeg;name=image.jpg;size={};base64,", image.size);
    base64::engine::general_purpose::STANDARD.encode_string(jpeg.bytes, &mut image.url);
    image.image_id.clear();
    image.uuid.clear();
    MediaSource::Blob(image.url.clone())
}
