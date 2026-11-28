use super::*;

pub(super) fn requires_media_upload(content: Option<&Elem>) -> bool {
    match content {
        Some(Elem::File(file)) => upload_source(&file.file_id, Some(&file.url)).is_some(),
        Some(Elem::Image(image)) => image
            .source
            .iter()
            .chain(image.thumbnail.iter())
            .any(|info| image_info_media_source(info).is_some()),
        Some(Elem::Video(video)) => upload_source(
            &video.video_id,
            video.source.as_ref().map(|s| s.url.as_str()),
        )
        .is_some(),
        Some(Elem::Audio(audio)) => upload_source(
            &audio.audio_id,
            audio.source.as_ref().map(|s| s.url.as_str()),
        )
        .is_some(),
        Some(Elem::ImageGroup(group)) => group
            .images
            .iter()
            .any(|info| image_info_media_source(info).is_some()),
        _ => false,
    }
}

pub(super) fn upload_source(id: &str, url: Option<&str>) -> Option<MediaSourceDescriptor> {
    extract_media_source(id).or_else(|| url.and_then(extract_media_source))
}

pub(super) fn image_info_media_source(info: &ImageInfoElem) -> Option<MediaSourceDescriptor> {
    let id = info.image_id.trim();
    if !id.is_empty()
        && let Some(source) = extract_media_source(id)
    {
        return Some(source);
    }
    let u = info.uuid.trim();
    if !u.is_empty()
        && let Some(source) = extract_media_source(u)
    {
        return Some(source);
    }
    extract_media_source(&info.url)
}

pub(super) fn same_media_source(a: &MediaSourceDescriptor, b: &MediaSourceDescriptor) -> bool {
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
        (ImageFormat::Gif as i32, true)
    } else if mime_lower.contains("png") && mime_lower.contains("apng") {
        (ImageFormat::Apng as i32, true)
    } else if mime_lower.contains("png") {
        (ImageFormat::Png as i32, false)
    } else if mime_lower.contains("jpeg") || mime_lower.contains("jpg") {
        (ImageFormat::Jpeg as i32, false)
    } else if mime_lower.contains("webp") {
        (ImageFormat::Webp as i32, false)
    } else if mime_lower.contains("bmp") {
        (ImageFormat::Bmp as i32, false)
    } else if mime_lower.contains("heic") || mime_lower.contains("heif") {
        (ImageFormat::Heic as i32, false)
    } else if mime_lower.contains("svg") {
        (ImageFormat::Svg as i32, false)
    } else {
        (ImageFormat::Unspecified as i32, false)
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
    })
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
        mime_type: uploaded.mime_type.clone(),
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
        mime_type: uploaded.mime_type.clone(),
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

pub(super) fn processed_media_from_source(
    mut source: MediaSourceDescriptor,
) -> Result<ProcessedMedia> {
    if matches!(source.kind, MediaSourceKind::Bytes) && source.locator.starts_with("data:") {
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
