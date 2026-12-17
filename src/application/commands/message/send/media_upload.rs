use super::*;

/// What the uploader reads for a media item named `locator`, when the message declared it a local
/// source; `None` for an uploaded id, whatever it looks like.
pub(super) fn pending_input(pending: &[MediaSource], locator: &str) -> Option<UploadInput> {
    pending_source(pending, locator).and_then(MediaSource::upload_source)
}

fn pending_source<'a>(pending: &'a [MediaSource], locator: &str) -> Option<&'a MediaSource> {
    let locator = locator.trim();
    if locator.is_empty() {
        return None;
    }
    pending
        .iter()
        .find(|source| source.locator().trim() == locator)
}

pub(super) fn upload_input(
    pending: &[MediaSource],
    id: &str,
    url: Option<&str>,
) -> Option<UploadInput> {
    pending_input(pending, id).or_else(|| url.and_then(|url| pending_input(pending, url)))
}

pub(super) fn image_info_upload_input(
    pending: &[MediaSource],
    info: &ImageInfoElem,
) -> Option<UploadInput> {
    image_source(pending, info).and_then(MediaSource::upload_source)
}

pub(super) fn image_source<'a>(
    pending: &'a [MediaSource],
    info: &ImageInfoElem,
) -> Option<&'a MediaSource> {
    pending_source(pending, &info.image_id)
        .or_else(|| pending_source(pending, &info.uuid))
        .or_else(|| pending_source(pending, &info.url))
}

pub(super) fn same_media_source(a: &UploadInput, b: &UploadInput) -> bool {
    std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind) && a.locator == b.locator
}

pub(super) fn uploaded_media_to_image_descriptor(
    uploaded: &UploadedMedia,
) -> Option<ImageInfoElem> {
    if uploaded.file_id.trim().is_empty() {
        return None;
    }
    let mime_lower = uploaded.mime_type.to_lowercase();
    let (format, animated) = if mime_lower.contains("gif") {
        (ImageFormat::Gif, true)
    } else if mime_lower.contains("png") && mime_lower.contains("apng") {
        (ImageFormat::Apng, true)
    } else if mime_lower.contains("png") {
        (ImageFormat::Png, false)
    } else if mime_lower.contains("jpeg") || mime_lower.contains("jpg") {
        (ImageFormat::Jpeg, false)
    } else if mime_lower.contains("webp") {
        (ImageFormat::Webp, false)
    } else if mime_lower.contains("bmp") {
        (ImageFormat::Bmp, false)
    } else if mime_lower.contains("heic") || mime_lower.contains("heif") {
        (ImageFormat::Heic, false)
    } else if mime_lower.contains("svg") {
        (ImageFormat::Svg, false)
    } else {
        (ImageFormat::Unspecified, false)
    };
    Some(ImageInfoElem {
        uuid: uploaded.file_id.clone(),
        image_id: uploaded.file_id.clone(),
        url: uploaded_media_display_url(uploaded),
        mime_type: uploaded.mime_type.clone(),
        size: uploaded.size,
        width: 0,
        height: 0,
        format,
        animated,
        blurhash: String::new(),
        local_path: None,
        placeholder_data_url: None,
    })
}

/// An uploaded picture's descriptor. The upload answers with no pixel size, so the one read from the
/// local file before it (`local`) stays.
pub(super) fn uploaded_image(
    uploaded: &UploadedMedia,
    local: Option<&ImageInfoElem>,
) -> Option<ImageInfoElem> {
    let mut image = uploaded_media_to_image_descriptor(uploaded)?;
    if let Some(local) = local {
        image.width = local.width;
        image.height = local.height;
    }
    Some(image)
}

/// What the upload says the file is, unless it says only "bytes": then what the local file said.
fn uploaded_mime(uploaded: &UploadedMedia, local: Option<&str>) -> String {
    let generic = |mime: &str| {
        matches!(
            mime.trim(),
            "" | "application/octet-stream" | "binary/octet-stream"
        )
    };
    match local {
        Some(local) if generic(&uploaded.mime_type) && !generic(local) => local.to_string(),
        _ => uploaded.mime_type.clone(),
    }
}

/// 上传结果只有 id/名字/类型/大小；时长和宽高是上传前从本地文件读出（或宿主给）的，
/// 换成上传后的描述时要从 `local` 带过来，否则发出去的视频时长又回到 0。
pub(super) fn uploaded_media_to_video_descriptor(
    uploaded: &UploadedMedia,
    local: Option<&VideoInfoElem>,
) -> Option<VideoInfoElem> {
    if uploaded.file_id.trim().is_empty() {
        return None;
    }
    Some(VideoInfoElem {
        uuid: uploaded.file_id.clone(),
        url: uploaded_media_display_url(uploaded),
        mime_type: uploaded_mime(uploaded, local.map(|local| local.mime_type.as_str())),
        size: uploaded.size,
        duration_ms: local.map_or(0, |local| local.duration_ms),
        width: local.map_or(0, |local| local.width),
        height: local.map_or(0, |local| local.height),
    })
}

pub(super) fn uploaded_media_to_audio_descriptor(
    uploaded: &UploadedMedia,
    local: Option<&AudioInfoElem>,
) -> Option<AudioInfoElem> {
    if uploaded.file_id.trim().is_empty() {
        return None;
    }
    Some(AudioInfoElem {
        uuid: uploaded.file_id.clone(),
        url: uploaded_media_display_url(uploaded),
        mime_type: uploaded_mime(uploaded, local.map(|local| local.mime_type.as_str())),
        size: uploaded.size,
        duration_ms: local.map_or(0, |local| local.duration_ms),
    })
}

/// The address an uploaded file goes out with: none. The message carries the file id and every reader resolves it
/// through `media.get_url`, which answers with whatever this deployment can serve — a public address, or a presigned
/// one for a private bucket.
///
/// The upload response's own addresses cannot stand in for that. For a private object `url` is a presigned link that
/// expires, and `cdn_url` is `cdn_base + object path` with no signature, which the bucket refuses (403): a message
/// stamped with either showed "image failed to load" to its sender and to everyone who received it.
pub(super) fn uploaded_media_display_url(_uploaded: &UploadedMedia) -> String {
    String::new()
}

pub(super) fn processed_media_from_source(mut source: UploadInput) -> Result<ProcessedMedia> {
    if matches!(source.kind, UploadInputKind::Bytes) && source.locator.starts_with("data:") {
        let (payload, metadata) =
            decode_data_media_source(&source.locator, source.metadata.clone().unwrap_or_default())?;
        source.metadata = Some(metadata.clone());
        return Ok(ProcessedMedia {
            source,
            metadata,
            payload: Some(payload),
        });
    }

    let metadata = source.metadata.clone().unwrap_or_default();
    Ok(ProcessedMedia {
        source,
        metadata,
        payload: None,
    })
}

pub(super) fn decode_data_media_source(
    locator: &str,
    fallback: MediaMetadata,
) -> Result<(Vec<u8>, MediaMetadata)> {
    let Some((header, body)) = locator.split_once(',') else {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "invalid data media source",
        ));
    };
    let header = header.strip_prefix("data:").unwrap_or(header);
    let mut mime_type = fallback.mime_type;
    let mut file_name = fallback.file_name;
    let mut declared_size = fallback.size;
    let mut base64_encoded = false;

    for part in header.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part.eq_ignore_ascii_case("base64") {
            base64_encoded = true;
            continue;
        }
        if let Some((key, value)) = part.split_once('=') {
            match key {
                "name" => file_name = percent_decode(value),
                "size" => declared_size = value.parse::<u64>().unwrap_or(declared_size),
                _ => {}
            }
            continue;
        }
        if part.contains('/') {
            mime_type = part.to_string();
        }
    }

    if !base64_encoded {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "data media source must be base64 encoded",
        ));
    }
    let payload = base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|error| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                format!("invalid data media payload: {error}"),
            )
        })?;
    if mime_type.trim().is_empty() {
        mime_type = "application/octet-stream".to_string();
    }
    if file_name.trim().is_empty() {
        file_name = default_file_name_for_mime(&mime_type).to_string();
    }
    if declared_size == 0 {
        declared_size = payload.len() as u64;
    }

    Ok((
        payload,
        MediaMetadata {
            file_name,
            mime_type,
            size: declared_size,
            width: fallback.width,
            height: fallback.height,
            duration_ms: fallback.duration_ms,
            extra: fallback.extra,
        },
    ))
}

pub(super) fn percent_decode(value: &str) -> String {
    let mut out = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_value(bytes[i + 1]);
            let lo = hex_value(bytes[i + 2]);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_string())
}

pub(super) fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(super) fn default_file_name_for_mime(mime_type: &str) -> &'static str {
    if mime_type.starts_with("image/") {
        "image-upload"
    } else if mime_type.starts_with("video/") {
        "video-upload"
    } else if mime_type.starts_with("audio/") {
        "audio-upload"
    } else {
        "file-upload"
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/message/send/media_upload/tests.rs"]
mod tests;
