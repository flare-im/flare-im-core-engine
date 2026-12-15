use std::collections::HashMap;
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::domain::UploadedMedia;
use crate::domain::{MediaUploadManifestVo, MediaUploadPartVo};
use crate::domain::{UploadPhase, UploadProgress, UploadProgressCallback};
use crate::infrastructure::transport::{
    SentBytesCallback, UploadFileHttpResponse, UploadFileMetadataHttp,
};

/// 单次 PUT 的已发送字节 → `Uploading` 进度事件。没有进度订阅者时返回 `None`，
/// 传输层就走不计数的原路径。
pub(super) fn single_put_progress(
    on_progress: Option<&UploadProgressCallback>,
    file_name: &str,
    upload_id: &str,
    total_bytes: u64,
) -> Option<SentBytesCallback> {
    let on_progress = on_progress?.clone();
    let file_name = file_name.to_string();
    let upload_id = upload_id.to_string();
    Some(Arc::new(move |uploaded_bytes: u64| {
        on_progress(UploadProgress {
            file_name: file_name.clone(),
            upload_id: upload_id.clone(),
            phase: UploadPhase::Uploading,
            uploaded_bytes,
            total_bytes,
            chunk_index: Some(0),
            total_chunks: Some(1),
        });
    }))
}

pub(super) fn compute_bytes_fingerprints(data: &[u8]) -> (String, String, Option<String>) {
    let file_size = data.len() as u64;
    let head_len = usize::try_from(file_size.min(1024 * 1024)).unwrap_or(0);
    let head = &data[..head_len];
    let tail_len = usize::try_from(file_size.min(1024 * 1024)).unwrap_or(0);
    let tail = if tail_len == 0 {
        &[]
    } else {
        &data[data.len().saturating_sub(tail_len)..]
    };
    let (fingerprint, head_tail_sha256) = compute_head_tail_fingerprints(file_size, head, tail);
    (
        fingerprint,
        head_tail_sha256,
        Some(hex::encode(Sha256::digest(data))),
    )
}

pub(super) fn compute_head_tail_fingerprints(
    file_size: u64,
    head: &[u8],
    tail: &[u8],
) -> (String, String) {
    let head_hash = hex::encode(Sha256::digest(head));
    let tail_hash = hex::encode(Sha256::digest(tail));
    let head_tail_sha256 = hex::encode(Sha256::digest(
        format!("{head_hash}:{tail_hash}:{file_size}").as_bytes(),
    ));
    let fingerprint = hex::encode(Sha256::digest(
        format!("{file_size}:{head_hash}:{tail_hash}").as_bytes(),
    ));
    (fingerprint, head_tail_sha256)
}

pub(super) fn build_upload_parts_from_manifest(
    manifest: &MediaUploadManifestVo,
) -> Vec<MediaUploadPartVo> {
    build_upload_parts(
        manifest.file_size,
        u64::from(manifest.part_size.max(1)),
        manifest.total_parts,
        &manifest.local_upload_id,
    )
}

pub(super) fn build_upload_parts(
    file_size: u64,
    part_size: u64,
    total_parts: u32,
    upload_id: &str,
) -> Vec<MediaUploadPartVo> {
    let total_parts = total_parts.max(1);
    let part_size = part_size.max(1);
    let mut parts = Vec::with_capacity(total_parts as usize);
    for idx in 0..total_parts {
        let part_number = idx + 1;
        let offset = u64::from(idx) * part_size;
        let remaining = file_size.saturating_sub(offset);
        let size = remaining.min(part_size);
        parts.push(MediaUploadPartVo {
            local_upload_id: upload_id.to_string(),
            part_number,
            offset,
            size,
            sha256: String::new(),
            etag: None,
            uploaded: false,
        });
    }
    parts
}

pub(super) fn build_control_headers(trace_seed: &str) -> HashMap<String, String> {
    HashMap::from([(
        "x-trace-id".to_string(),
        format!("sdk-upload-{trace_seed}-{}", rand::random::<u32>()),
    )])
}

pub(super) fn random_upload_id(prefix: &str) -> String {
    format!(
        "{prefix}-{}-{}",
        chrono::Utc::now().timestamp_millis(),
        rand::random::<u32>()
    )
}

pub(super) fn upload_file_to_uploaded_media(
    data: UploadFileHttpResponse,
    fallback_file_name: String,
    fallback_mime_type: String,
    fallback_size: i64,
) -> UploadedMedia {
    let (resolved_name, resolved_mime, resolved_size) = if let Some(info) = data.info {
        (info.file_name, info.mime_type, info.size)
    } else {
        (fallback_file_name, fallback_mime_type, fallback_size)
    };
    UploadedMedia {
        file_id: data.file_id,
        file_name: resolved_name,
        mime_type: resolved_mime,
        size: resolved_size,
        url: data.url,
        cdn_url: data.cdn_url,
    }
}

pub(super) fn build_upload_metadata(
    file_name: String,
    mime_type: String,
    file_size: i64,
    file_type: i32,
    upload_id: String,
    user_id: String,
    purpose: crate::domain::UploadPurpose,
) -> UploadFileMetadataHttp {
    UploadFileMetadataHttp {
        file_name,
        mime_type,
        file_size,
        file_type,
        upload_id: upload_id.clone(),
        metadata: if purpose != crate::domain::UploadPurpose::General {
            HashMap::from([("purpose".into(), purpose.as_str().into())])
        } else {
            HashMap::new()
        },
        user_id,
        trace_id: upload_id,
        namespace: if purpose != crate::domain::UploadPurpose::General {
            "profile"
        } else {
            "im.message"
        }
        .into(),
        business_tag: if purpose != crate::domain::UploadPurpose::General {
            purpose.as_str()
        } else {
            "chat_attachment"
        }
        .into(),
        bucket: String::new(),
        object_key: String::new(),
        labels: HashMap::new(),
    }
}

pub(super) fn bind_upload_purpose(
    fingerprint: String,
    purpose: crate::domain::UploadPurpose,
) -> String {
    use sha2::{Digest as _, Sha256};
    if purpose == crate::domain::UploadPurpose::General {
        fingerprint
    } else {
        format!(
            "{:x}",
            Sha256::digest(format!("{}|{fingerprint}", purpose.as_str()).as_bytes())
        )
    }
}

pub(super) fn infer_file_type(mime: &str) -> i32 {
    if mime.starts_with("image/") {
        1
    } else if mime.starts_with("video/") {
        2
    } else if mime.starts_with("audio/") {
        3
    } else if mime == "application/pdf"
        || mime.starts_with("application/")
        || mime.starts_with("text/")
    {
        4
    } else {
        5
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/media/upload_shared/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/media/upload_shared/avatar_publication_tests.rs"]
mod avatar_publication_tests;
