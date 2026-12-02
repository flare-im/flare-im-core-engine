use super::*;

pub(crate) fn attach_local_media_preview(probe: &dyn MediaProbe, message: &mut IMMessage) {
    let Some(ref mut content) = message.content else {
        return;
    };
    match content {
        Elem::File(file) => {
            if file.url.trim().is_empty()
                && let Some(locator) = local_preview_locator(&file.file_id)
            {
                file.url = locator;
            }
            // 上传完成前气泡就要有文件名、大小、类型：以前要等上传结果回填，
            // 上传期间文件气泡只有一个没名字的图标。
            if let Some(facts) = local_media_facts(probe, &file.file_id) {
                if file.file_name.trim().is_empty() {
                    file.file_name = facts.file_name;
                }
                if file.file_size <= 0 {
                    file.file_size = facts.size;
                }
                if file.mime_type.trim().is_empty() {
                    file.mime_type = facts.mime_type;
                }
            }
        }
        Elem::Image(image) => {
            if let Some(source) = image.source.as_mut() {
                attach_image_preview(source);
                fill_local_facts(
                    probe,
                    &source.image_id.clone(),
                    &mut source.mime_type,
                    &mut source.size,
                );
            }
            if let Some(thumbnail) = image.thumbnail.as_mut() {
                attach_image_preview(thumbnail);
            }
            if image.thumbnail.is_none() {
                image.thumbnail = image.source.clone();
            }
        }
        Elem::ImageGroup(group) => {
            for image in &mut group.images {
                attach_image_preview(image);
                let locator = image.image_id.clone();
                fill_local_facts(probe, &locator, &mut image.mime_type, &mut image.size);
            }
        }
        Elem::Video(video) => {
            if video.source.is_none()
                && let Some(locator) = local_preview_locator(&video.video_id)
            {
                video.source = Some(VideoInfoElem {
                    uuid: video.video_id.clone(),
                    url: locator,
                    mime_type: String::new(),
                    size: 0,
                    duration_ms: 0,
                    width: 0,
                    height: 0,
                });
            }
            if let Some(source) = video.source.as_mut() {
                attach_video_preview(source, &video.video_id);
                fill_local_facts(
                    probe,
                    &video.video_id,
                    &mut source.mime_type,
                    &mut source.size,
                );
                fill_local_duration(probe, &video.video_id, &source.url, &mut source.duration_ms);
            }
        }
        Elem::Audio(audio) => {
            if audio.source.is_none()
                && let Some(locator) = local_preview_locator(&audio.audio_id)
            {
                audio.source = Some(AudioInfoElem {
                    uuid: audio.audio_id.clone(),
                    url: locator,
                    mime_type: String::new(),
                    size: 0,
                    duration_ms: 0,
                });
            }
            if let Some(source) = audio.source.as_mut() {
                attach_audio_preview(source, &audio.audio_id);
                fill_local_facts(
                    probe,
                    &audio.audio_id,
                    &mut source.mime_type,
                    &mut source.size,
                );
                fill_local_duration(probe, &audio.audio_id, &source.url, &mut source.duration_ms);
            }
        }
        _ => {}
    }
    message.encoded_content.clear();
}

pub(super) fn attach_image_preview(info: &mut ImageInfoElem) {
    if !info.url.trim().is_empty() {
        return;
    }
    let locator =
        local_preview_locator(&info.image_id).or_else(|| local_preview_locator(&info.uuid));
    if let Some(locator) = locator {
        info.url = locator;
    }
}

pub(super) fn attach_video_preview(info: &mut VideoInfoElem, fallback: &str) {
    if !info.url.trim().is_empty() {
        return;
    }
    let locator = local_preview_locator(&info.uuid).or_else(|| local_preview_locator(fallback));
    if let Some(locator) = locator {
        info.url = locator;
    }
}

pub(super) fn attach_audio_preview(info: &mut AudioInfoElem, fallback: &str) {
    if !info.url.trim().is_empty() {
        return;
    }
    let locator = local_preview_locator(&info.uuid).or_else(|| local_preview_locator(fallback));
    if let Some(locator) = locator {
        info.url = locator;
    }
}

/// 从本地媒体来源读出的文件名、大小、类型（上传前就能显示）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalMediaFacts {
    file_name: String,
    size: i64,
    mime_type: String,
}

pub(super) fn fill_local_facts(
    probe: &dyn MediaProbe,
    locator: &str,
    mime_type: &mut String,
    size: &mut i64,
) {
    if let Some(facts) = local_media_facts(probe, locator) {
        if mime_type.trim().is_empty() {
            *mime_type = facts.mime_type;
        }
        if *size <= 0 {
            *size = facts.size;
        }
    }
}

/// 音视频没带时长（0）时，从本地文件头读出来：MP4/MOV/M4A 读 `mvhd`，WAV 读 `fmt `/`data`。
///
/// 宿主按本地路径发音视频通常不传时长（Flutter `createMedia(path, 'video')`、kit 录的
/// pcm16 `.wav` 语音都没有），以前气泡在各端都显示 00:00。只读容器头；webm、截断文件、
/// 非本地路径（`data:`、`content://`、`blob:`）读不出就维持 0，绝不因此让发送失败。
pub(super) fn fill_local_duration(
    probe: &dyn MediaProbe,
    media_id: &str,
    preview_url: &str,
    duration_ms: &mut i64,
) {
    if *duration_ms > 0 {
        return;
    }
    if let Some(ms) = local_container_duration_ms(probe, media_id)
        .or_else(|| local_container_duration_ms(probe, preview_url))
    {
        *duration_ms = ms;
    }
}

pub(super) fn local_container_duration_ms(probe: &dyn MediaProbe, locator: &str) -> Option<i64> {
    let source = extract_media_source(locator)?;
    if !matches!(source.kind, MediaSourceKind::Path) {
        return None;
    }
    let duration = probe.duration_ms(std::path::Path::new(&source.locator));
    duration.and_then(|ms| i64::try_from(ms).ok())
}

/// `data:<mime>;name=<编码后的文件名>;size=<字节数>;base64,…` 读头部；本地路径读文件名，
/// 原生端再读文件大小。认不出的来源（blob:、content:// 等）返回 `None`，交给上传结果回填。
fn local_media_facts(probe: &dyn MediaProbe, locator: &str) -> Option<LocalMediaFacts> {
    let source = extract_media_source(locator)?;
    match source.kind {
        MediaSourceKind::Bytes if source.locator.starts_with("data:") => {
            let (header, body) = source.locator.split_once(',')?;
            let header = header.strip_prefix("data:").unwrap_or(header);
            let mut facts = LocalMediaFacts {
                file_name: String::new(),
                size: 0,
                mime_type: String::new(),
            };
            let mut base64_encoded = false;
            for part in header.split(';').map(str::trim).filter(|p| !p.is_empty()) {
                if part.eq_ignore_ascii_case("base64") {
                    base64_encoded = true;
                } else if let Some((key, value)) = part.split_once('=') {
                    match key {
                        "name" => facts.file_name = percent_decode(value),
                        "size" => facts.size = value.parse::<i64>().unwrap_or(0),
                        _ => {}
                    }
                } else if part.contains('/') {
                    facts.mime_type = part.to_string();
                }
            }
            if facts.size <= 0 && base64_encoded {
                let body = body.trim_end();
                let padding = body.chars().rev().take_while(|c| *c == '=').count();
                facts.size = ((body.len() / 4) * 3).saturating_sub(padding) as i64;
            }
            if facts.mime_type.is_empty() {
                facts.mime_type = mime_type_for_name(&facts.file_name);
            }
            Some(facts)
        }
        MediaSourceKind::Path => {
            let path = std::path::Path::new(&source.locator);
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let size = probe.file_size(path);
            let mime_type = mime_type_for_name(&file_name);
            Some(LocalMediaFacts {
                file_name,
                size,
                mime_type,
            })
        }
        _ => None,
    }
}

/// 按扩展名给出 MIME；认不出返回空串（不硬塞 octet-stream，让上传结果来定）。
pub(super) fn mime_type_for_name(file_name: &str) -> String {
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "",
    }
    .to_string()
}

pub(super) fn local_preview_locator(value: &str) -> Option<String> {
    extract_media_source(value).map(|source| match source.kind {
        MediaSourceKind::Path => source.locator,
        MediaSourceKind::Uri
        | MediaSourceKind::Asset
        | MediaSourceKind::Blob
        | MediaSourceKind::Bytes
        | MediaSourceKind::Custom(_) => source.locator,
    })
}

/// 识别「可上传媒体源」：Unix/Windows path、`file://`、Android `content://`、
/// iOS `ph://`/`assets-library://`、RN/uni-app 临时 URI、Web `blob:`/`data:`。
pub(super) fn extract_media_source(input: &str) -> Option<MediaSourceDescriptor> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if input.starts_with('/') || input.starts_with("./") || input.starts_with("../") {
        return Some(MediaSourceDescriptor::path(input));
    }
    // Windows: C:\path 或 C:/path
    let b = input.as_bytes();
    if input.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return Some(MediaSourceDescriptor::path(input));
    }
    // UNC \\server\share
    if input.starts_with("\\\\") {
        return Some(MediaSourceDescriptor::path(input));
    }
    if let Some(rest) = input.strip_prefix("file://") {
        let path_str = file_url_to_path_string(rest)?;
        return Some(MediaSourceDescriptor::path(path_str));
    }
    if input.starts_with("content://")
        || input.starts_with("rnfs://")
        || input.starts_with("wxfile://")
        || input.starts_with("uni://")
    {
        return Some(MediaSourceDescriptor::uri(input));
    }
    if input.starts_with("ph://")
        || input.starts_with("assets-library://")
        || input.starts_with("asset://")
        || input.starts_with("assets://")
    {
        return Some(MediaSourceDescriptor::asset(input));
    }
    if input.starts_with("blob:") {
        return Some(MediaSourceDescriptor::blob(input));
    }
    if input.starts_with("data:") {
        return Some(MediaSourceDescriptor::bytes(input, Default::default()));
    }
    None
}

/// `file://` 之后的路径段：`/Users/...` 保留；`/C:/...` 去掉前导 `/` 得到 `C:/...`。
pub(super) fn file_url_to_path_string(after_scheme: &str) -> Option<String> {
    if after_scheme.is_empty() {
        return None;
    }
    if after_scheme.starts_with('/')
        && after_scheme.len() >= 3
        && after_scheme.as_bytes()[2] == b':'
        && after_scheme.as_bytes()[1].is_ascii_alphabetic()
    {
        return Some(after_scheme[1..].to_string());
    }
    Some(after_scheme.to_string())
}
