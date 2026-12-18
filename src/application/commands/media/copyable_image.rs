use crate::application::commands::media::operations::MediaOperations;
use crate::domain::content::model::message_elem::ImageInfoElem;
use crate::domain::media::ImageVariantPolicy;
use crate::domain::media::port::{EncodedImage, MediaTranscoder, MessageMediaReference};
use crate::domain::{Elem, IMMessage, MessageStatus};
use crate::error::{CoreSdkError, ErrorCode, Result};

pub struct CopyableImageRequest {
    pub message_id: String,
    pub image_index: Option<u32>,
    pub quoted: bool,
}

#[derive(Debug)]
pub struct CopyableImageResponse {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(PartialEq, Eq)]
struct ImageSelection {
    reference: MessageMediaReference,
    original: Option<String>,
    fallback: Option<String>,
}

pub(crate) async fn copyable_image(
    media: &MediaOperations,
    transcoder: Option<&dyn MediaTranscoder>,
    request: CopyableImageRequest,
) -> Result<CopyableImageResponse> {
    if request.message_id.trim().is_empty() || request.message_id.len() > 128 {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "messageId",
        ));
    }
    let target = select(media, &request).await?;
    let transcoder = transcoder.ok_or_else(|| {
        CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            "flare.media.image_copy_unavailable",
        )
    })?;
    let original = match &target.original {
        Some(id) => transcode(media, transcoder, id, &target.reference, None).await?,
        None => None,
    };
    let png = match (original, &target.fallback) {
        (Some(png), _) => Some(png),
        (None, Some(id)) => {
            if target.original.is_some() {
                ensure_selected(media, &request, &target).await?;
            }
            transcode(
                media,
                transcoder,
                id,
                &target.reference,
                Some(ImageVariantPolicy::ORIGINAL_EDGE),
            )
            .await?
        }
        (None, None) => None,
    }
    .ok_or_else(|| {
        CoreSdkError::localized(
            ErrorCode::MessageFormatError,
            "flare.media.image_copy_decode_failed",
        )
    })?;

    // A remote cache fill or codec can finish after a retention or recall update.
    ensure_selected(media, &request, &target).await?;
    #[cfg(target_arch = "wasm32")]
    media.copy_image_session()?.active_scope()?;
    Ok(CopyableImageResponse {
        bytes: png.bytes,
        width: png.width,
        height: png.height,
    })
}

async fn ensure_selected(
    media: &MediaOperations,
    request: &CopyableImageRequest,
    target: &ImageSelection,
) -> Result<()> {
    if &select(media, request).await? != target {
        return Err(denied("flare.media.image_copy_changed"));
    }
    Ok(())
}

async fn select(media: &MediaOperations, request: &CopyableImageRequest) -> Result<ImageSelection> {
    let row = media
        .plan
        .find_local_message(&request.message_id)
        .await?
        .ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::MessageNotFound,
                "flare.media.image_copy_message_not_found",
            )
        })?;
    check_copy_allowed(&row, media.plan.now_ms())?;
    let quoted_source = if request.quoted {
        let Some(Elem::Quote(quote)) = row.content.as_ref() else {
            return Err(no_image());
        };
        let source = media
            .plan
            .find_local_message(&quote.quoted_message_id)
            .await?
            .filter(|source| source.conversation_id == row.conversation_id)
            .ok_or_else(|| denied("flare.media.image_copy_quote_unavailable"))?;
        check_copy_allowed(&source, media.plan.now_ms())?;
        Some(source)
    } else {
        None
    };
    let (content, reference_row) = match (row.content.as_ref(), quoted_source.as_ref()) {
        (Some(Elem::Quote(quote)), Some(source)) => (quote.quoted_content.as_deref(), source),
        (Some(Elem::Quote(quote)), None) => (quote.current_content.as_deref(), &row),
        (content, _) => (content, &row),
    };
    let (mut original, mut fallback) = picture_ids(content, request.image_index);
    if let Some(source) = quoted_source.as_ref() {
        let content = match source.content.as_ref() {
            Some(Elem::Quote(quote)) => quote.current_content.as_deref(),
            content => content,
        };
        let (source_original, source_fallback) = picture_ids(content, request.image_index);
        original = original.filter(|id| Some(id) == source_original.as_ref());
        fallback = fallback.filter(|id| Some(id) == source_fallback.as_ref());
    }
    if original.is_none() && fallback.is_none() {
        return Err(no_image());
    }
    let seq = i64::try_from(reference_row.conversation_seq).map_err(|_| {
        CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "flare.media.image_copy_message_seq",
        )
    })?;
    Ok(ImageSelection {
        reference: MessageMediaReference::new(reference_row.conversation_id.clone(), seq)?,
        original,
        fallback,
    })
}

fn picture_ids(content: Option<&Elem>, index: Option<u32>) -> (Option<String>, Option<String>) {
    let index = index.unwrap_or(0);
    let (original, fallback) = match content {
        Some(Elem::Image(image)) if index == 0 => (image.source.as_ref(), image.thumbnail.as_ref()),
        Some(Elem::ImageGroup(group)) => {
            let original = usize::try_from(index)
                .ok()
                .and_then(|index| group.images.get(index));
            let fallback = original.and_then(|_| {
                group
                    .thumbnails
                    .iter()
                    .find(|slot| slot.image_index == index)
                    .map(|slot| &slot.thumbnail)
            });
            (original, fallback)
        }
        _ => (None, None),
    };
    let original = original.and_then(stored_id);
    let fallback = fallback
        .and_then(stored_id)
        .filter(|id| Some(id) != original.as_ref());
    (original, fallback)
}

fn no_image() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        "flare.media.image_copy_no_image",
    )
}

fn stored_id(image: &ImageInfoElem) -> Option<String> {
    [&image.image_id, &image.uuid]
        .into_iter()
        .map(|id| id.trim())
        .find(|id| !id.is_empty())
        .map(str::to_owned)
}

fn check_copy_allowed(row: &IMMessage, now_ms: u64) -> Result<()> {
    if row.is_recalled || row.status == MessageStatus::Recalled {
        return Err(denied("flare.media.image_copy_recalled"));
    }
    if row.status == MessageStatus::Deleted {
        return Err(denied("flare.media.image_copy_deleted"));
    }
    if row.after_read() {
        return Err(denied("flare.media.image_copy_after_read"));
    }
    let expired = [
        row.retention_policy.as_ref().and_then(|p| p.expire_at),
        row.retention_state.as_ref().and_then(|s| s.expire_at),
    ]
    .into_iter()
    .flatten()
    .any(|at| u64::try_from(at).is_ok_and(|at| at > 0 && now_ms >= at));
    if expired
        || row.retention_state.as_ref().is_some_and(|state| {
            state.expired_at.is_some()
                || state.purged_at.is_some()
                || matches!(
                    state.lifecycle(),
                    flare_im_core_protocol::common::MessageRetentionLifecycle::Expired
                        | flare_im_core_protocol::common::MessageRetentionLifecycle::Purged
                )
        })
    {
        return Err(denied("flare.media.image_copy_expired"));
    }
    if row.content_restricted() {
        return Err(denied("flare.media.image_copy_restricted"));
    }
    Ok(())
}

fn denied(reason: &str) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::PermissionDenied, reason)
}

async fn transcode(
    media: &MediaOperations,
    transcoder: &dyn MediaTranscoder,
    id: &str,
    reference: &MessageMediaReference,
    max_edge: Option<u32>,
) -> Result<Option<EncodedImage>> {
    #[cfg(not(target_arch = "wasm32"))]
    let png = {
        let source = match media.copy_image_source(id, reference).await {
            Ok(source) => source,
            Err(error)
                if error.code() == Some(ErrorCode::ResourceExhausted) && max_edge.is_none() =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        transcoder.image_to_png(source, max_edge).await
    };
    #[cfg(target_arch = "wasm32")]
    let png = transcoder
        .image_to_png(
            crate::domain::media::port::CopyImageSource::Remote {
                file_id: id,
                reference,
                session: media.copy_image_session()?,
            },
            max_edge,
        )
        .await;
    png
}
