//! 原生端「保存到本机」与媒体缓存填充的底层步骤：平台默认下载目录、目录可写校验、
//! 流式落盘到临时文件（完成才改名、失败必清理）、从网络填充本地缓存。

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::domain::{FileDownloadProgress, FileDownloadProgressCallback};
use crate::domain::{MediaCacheEntryVo, MediaCacheStore};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::transport::HttpClient;

/// 显示时自动缓存的单个文件上限：图片与缩略图都远小于它，超过的（大视频）只在显式保存时落盘。
pub(super) const AUTO_CACHE_MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;

/// 平台约定的「下载」根目录（不含子文件夹）。
///
/// - macOS / Windows / Linux：系统「下载」文件夹。
/// - Android：共享存储的 `Download/`（Android 11 起应用可直接在此创建文件，文件管理器与相册可见）。
/// - iOS：应用沙盒的 `Documents/`（开启文件共享后在「文件」App 里可见；沙盒里的 `Downloads/` 用户看不到）。
pub(super) fn platform_default_download_root() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let base = std::env::var_os("EXTERNAL_STORAGE")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| PathBuf::from("/storage/emulated/0"));
        return Some(base.join("Download"));
    }
    #[cfg(target_os = "ios")]
    {
        return dirs::document_dir();
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        dirs::download_dir().or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
    }
}

/// 创建目录并实际写一次探测文件：目录存在不代表可写（Android 共享存储、只读卷、沙盒外路径）。
pub(super) async fn ensure_writable_dir(dir: &Path) -> Result<()> {
    if !dir.is_absolute() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "download directory must be an absolute path",
        ));
    }
    tokio::fs::create_dir_all(dir).await.map_err(|e| {
        CoreSdkError::localized(
            ErrorCode::PermissionDenied,
            format!("download directory is not usable: {e}"),
        )
    })?;
    let probe = dir.join(format!(
        ".flare-write-test-{}",
        uuid::Uuid::new_v4().simple()
    ));
    tokio::fs::write(&probe, b"").await.map_err(|e| {
        CoreSdkError::localized(
            ErrorCode::PermissionDenied,
            format!("download directory is not writable: {e}"),
        )
    })?;
    // A failed cleanup does not change the result of the directory write probe.
    let _ = tokio::fs::remove_file(&probe).await;
    Ok(())
}

/// 常见媒体类型的扩展名：保存时名字没有扩展名（图片、视频通常没有文件名）就按类型补上，
/// 否则存下来的文件系统打不开。
pub(super) fn extension_for_mime(mime: &str) -> Option<&'static str> {
    let essence = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    Some(match essence.as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "audio/mpeg" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/aac" => "aac",
        "audio/ogg" => "ogg",
        "audio/wav" | "audio/x-wav" => "wav",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "text/plain" => "txt",
        _ => return None,
    })
}

pub(super) fn downloaded_image_type(head: &[u8]) -> Option<(&'static str, &'static str)> {
    if let Some(kind) =
        infer::get(head).filter(|kind| kind.matcher_type() == infer::MatcherType::Image)
    {
        return Some((kind.mime_type(), kind.extension()));
    }
    // SVG has a document root instead of a binary signature.
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(head);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event().ok()? {
            Event::Start(root) | Event::Empty(root) => {
                return (root.local_name().as_ref() == "svg").then_some(("image/svg+xml", "svg"));
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
            _ => return None,
        }
    }
}

/// Each transfer stages under its own hidden name in the destination directory.
pub(super) fn download_temp_path(directory: &Path) -> PathBuf {
    directory.join(format!(".{}.flaredownload", uuid::Uuid::new_v4().simple()))
}

/// 一次落盘的结果。
pub(super) struct WrittenFile {
    pub size: u64,
    /// 响应头里的 `Content-Type`（去掉参数）；本地复制时为 `None`。
    pub content_type: Option<String>,
}

fn emit_progress(on: Option<&FileDownloadProgressCallback>, downloaded: u64, total: Option<u64>) {
    if let Some(cb) = on {
        cb(FileDownloadProgress { downloaded, total });
    }
}

pub(super) fn check_budget(
    total: Option<u64>,
    downloaded: u64,
    incoming: u64,
    max_bytes: u64,
) -> Result<()> {
    if total.is_some_and(|t| t > max_bytes) || downloaded.saturating_add(incoming) > max_bytes {
        return Err(CoreSdkError::localized(
            ErrorCode::ResourceExhausted,
            format!("download exceeds {max_bytes} bytes"),
        ));
    }
    Ok(())
}

pub(super) fn cancelled_error() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::OperationFailed, "download cancelled")
}

async fn wait_for_cancellation(cancellation: Option<&CancellationToken>) {
    match cancellation {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

/// 把 HTTP 响应流式写到 `dest`。任何失败或取消都删掉 `dest`。
pub(super) async fn stream_http_to_file(
    response: impl Future<Output = Result<reqwest::Response>>,
    dest: &Path,
    max_bytes: u64,
    cancellation: Option<&CancellationToken>,
    on_progress: Option<&FileDownloadProgressCallback>,
) -> Result<WrittenFile> {
    let result = async {
        let resp = tokio::select! {
            _ = wait_for_cancellation(cancellation) => return Err(cancelled_error()),
            response = response => response?,
        };
        let total = resp.content_length();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| {
                v.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            })
            .filter(|v| !v.is_empty());
        check_budget(total, 0, 0, max_bytes)?;
        emit_progress(on_progress, 0, total);
        if cancellation.is_some_and(CancellationToken::is_cancelled) {
            return Err(cancelled_error());
        }
        let mut stream = resp.bytes_stream();
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("create dest: {e}")))?;
        let mut downloaded: u64 = 0;
        while let Some(item) = tokio::select! {
            _ = wait_for_cancellation(cancellation) => return Err(cancelled_error()),
            item = stream.next() => item,
        } {
            let chunk = item.map_err(|error| {
                CoreSdkError::localized(ErrorCode::NetworkError, format!("http chunk: {error}"))
            })?;
            check_budget(total, downloaded, chunk.len() as u64, max_bytes)?;
            file.write_all(&chunk)
                .await
                .map_err(|e| CoreSdkError::general_error(format!("write: {e}")))?;
            downloaded += chunk.len() as u64;
            emit_progress(on_progress, downloaded, total);
        }
        file.flush()
            .await
            .map_err(|e| CoreSdkError::general_error(format!("flush: {e}")))?;
        if let Some(total) = total
            && downloaded != total
        {
            let reason = format!("download truncated: {downloaded} of {total} bytes");
            return Err(if downloaded < total {
                CoreSdkError::localized(ErrorCode::NetworkError, reason)
            } else {
                CoreSdkError::system(reason)
            });
        }
        Ok(WrittenFile {
            size: downloaded,
            content_type,
        })
    }
    .await;
    if result.is_err() {
        // Preserve the transfer error if removing the incomplete file fails.
        let _ = tokio::fs::remove_file(dest).await;
    }
    result
}

/// 本地文件复制到 `dest`（带进度与取消）。任何失败或取消都删掉 `dest`。
pub(super) async fn copy_file_to(
    src: &Path,
    dest: &Path,
    max_bytes: u64,
    cancellation: Option<&CancellationToken>,
    on_progress: Option<&FileDownloadProgressCallback>,
) -> Result<WrittenFile> {
    let result = async {
        let metadata = match tokio::fs::metadata(src).await {
            Ok(metadata) if metadata.is_file() => metadata,
            _ => {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "source file does not exist",
                ));
            }
        };
        let total = metadata.len();
        check_budget(Some(total), 0, 0, max_bytes)?;
        emit_progress(on_progress, 0, Some(total));
        let mut reader = tokio::fs::File::open(src)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("open source: {e}")))?;
        let mut writer = tokio::fs::File::create(dest)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("create dest: {e}")))?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut copied: u64 = 0;
        loop {
            if cancellation.is_some_and(CancellationToken::is_cancelled) {
                return Err(cancelled_error());
            }
            let n = reader
                .read(&mut buf)
                .await
                .map_err(|e| CoreSdkError::general_error(format!("read: {e}")))?;
            if n == 0 {
                break;
            }
            writer
                .write_all(&buf[..n])
                .await
                .map_err(|e| CoreSdkError::general_error(format!("write: {e}")))?;
            copied += n as u64;
            emit_progress(on_progress, copied, Some(total));
        }
        writer
            .flush()
            .await
            .map_err(|e| CoreSdkError::general_error(format!("flush: {e}")))?;
        Ok(WrittenFile {
            size: copied,
            content_type: None,
        })
    }
    .await;
    if result.is_err() {
        // Preserve the copy error if removing the incomplete file fails.
        let _ = tokio::fs::remove_file(dest).await;
    }
    result
}

/// 读文件头若干字节（用于识别 MIME）。
pub(super) async fn read_head(path: &Path, len: usize) -> Vec<u8> {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return Vec::new();
    };
    let mut buf = vec![0u8; len];
    let mut filled = 0;
    while filled < len {
        match file.read(&mut buf[filled..]).await {
            Ok(0) | Err(_) => break,
            Ok(n) => filled += n,
        }
    }
    buf.truncate(filled);
    buf
}

/// 从网络把 `file_id` 填进本地缓存：流式写到缓存暂存目录，完成后整体登记。
///
/// `mime_of` 由调用方提供：响应头、URL 后缀、文件头依次推断。
pub(super) async fn fill_cache_from_url(
    http: &HttpClient,
    cache: &Arc<dyn MediaCacheStore>,
    file_id: &str,
    url: &str,
    retryable_status: bool,
    max_bytes: u64,
    mime_of: impl FnOnce(&str, Option<&str>, &[u8]) -> String,
) -> Result<MediaCacheEntryVo> {
    let staged = cache
        .staging_dir()
        .await?
        .join(format!("{}.part", uuid::Uuid::new_v4().simple()));
    let written = stream_http_to_file(
        http.get_response_direct_url(url, retryable_status),
        &staged,
        max_bytes,
        None,
        None,
    )
    .await?;
    let head = read_head(&staged, 16).await;
    let mime = mime_of(url, written.content_type.as_deref(), &head);
    let result = cache.put_file(file_id, &staged, &mime, true).await;
    if result.is_err() {
        // Preserve the cache error if the temporary file cannot be removed.
        let _ = tokio::fs::remove_file(&staged).await;
    }
    result
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/media/native_download/tests.rs"]
mod tests;
