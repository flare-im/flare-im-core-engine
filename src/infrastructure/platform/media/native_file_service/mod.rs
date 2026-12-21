//! 媒体上传与下载：直传分片、网关取链、本地缓存、附件下载到用户目录并落库。

use std::collections::HashMap;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::infrastructure::platform::media::access_memo::AccessMemo;
#[cfg(not(target_arch = "wasm32"))]
use crate::infrastructure::platform::media::native_download::{
    AUTO_CACHE_MAX_ENTRY_BYTES, WrittenFile, cancelled_error, copy_file_to, download_temp_path,
    downloaded_image_type, ensure_writable_dir, extension_for_mime, fill_cache_from_url,
    platform_default_download_root, read_head, stream_http_to_file,
};
use crate::infrastructure::platform::media::upload_shared::{
    bind_upload_purpose, build_control_headers as shared_build_control_headers,
    build_upload_metadata, build_upload_parts, build_upload_parts_from_manifest,
    compute_bytes_fingerprints, infer_file_type, random_upload_id, single_put_progress,
    upload_file_to_uploaded_media,
};
use async_trait::async_trait;
#[cfg(not(target_arch = "wasm32"))]
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
#[cfg(not(target_arch = "wasm32"))]
use tokio::io::AsyncWriteExt;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio::sync::RwLock;

use crate::domain::media::port::{
    MediaMetadata, MediaProcessor, MediaServiceAdapter, MediaUploader, ProcessedMedia, UploadInput,
    UploadInputKind, UploadProgressSink,
};
use crate::domain::session::port::TaskFuture;
use crate::domain::{
    DirectUploadTransportKindVo, MediaCacheAdmin, MediaCacheEntryVo, MediaCacheStore,
    MediaUploadManifestVo, UploadManifestState, UploadManifestStore, UploadSourceKind,
    UserDownloadDirectoryVo, UserFileDownloadResultVo, UserFileDownloadStore,
};
use crate::domain::{MediaAccessUrl, MediaResolvedAccess, UploadOptions, UploadedMedia};
use crate::domain::{UploadPhase, UploadProgress, UploadProgressCallback, UserFileDownloadRequest};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::transport::{
    CommitDirectUploadPartsHttpRequest, CommitDirectUploadPartsHttpResponse,
    CompleteDirectUploadHttpRequest, DeleteFileHttpRequest, DeleteFileHttpResponse,
    DirectUploadTransportKindHttp, GetDirectUploadStatusHttpResponse, GetFileUrlHttpRequest,
    GetFileUrlHttpResponse, HttpApiResponse, HttpClient, InitiateDirectUploadHttpRequest,
    InitiateDirectUploadHttpResponse, PresignDirectUploadPartsHttpRequest,
    PresignDirectUploadPartsHttpResponse, UploadFileHttpResponse, UploadedPartInfoHttp,
    unwrap_api_response,
};

const MAX_CONCURRENT_DIRECT_UPLOAD_PARTS: usize = 4;

type CacheWriteCallback = Arc<dyn Fn(&MediaCacheEntryVo) + Send + Sync>;

#[derive(Clone)]
pub struct MediaService {
    start_media_task: fn(TaskFuture) -> Option<tokio::task::JoinHandle<()>>,
    http: HttpClient,
    current_user_id: Arc<RwLock<String>>,
    upload_manifest_store: Option<Arc<dyn UploadManifestStore>>,
    media_cache_store: Option<Arc<dyn MediaCacheStore>>,
    media_cache_admin: Option<Arc<dyn MediaCacheAdmin>>,
    user_file_download_store: Option<Arc<dyn UserFileDownloadStore>>,
    download_cancellations: Arc<Mutex<HashMap<String, CancellationToken>>>,
    download_publish: Arc<tokio::sync::Mutex<()>>,
    access_memo: AccessMemo,
    /// One lock per `file_id` being cached: concurrent `cache_remote_media` calls for the
    /// same file download it once; the others wait and then read the cached copy.
    #[cfg(not(target_arch = "wasm32"))]
    cache_fills: download::CacheFills,
    cache_written: Option<CacheWriteCallback>,
    /// Bounds how many different files download into the cache at once.
    #[cfg(not(target_arch = "wasm32"))]
    cache_fill_permits: Arc<tokio::sync::Semaphore>,
}

struct NewUploadManifest<'a> {
    user_id: &'a str,
    source_locator: &'a str,
    file_name: &'a str,
    mime_type: &'a str,
    file_size: u64,
    file_fingerprint: &'a str,
    head_tail_sha256: &'a str,
    full_sha256: Option<String>,
}

struct UploadedDirectPart {
    part_number: u32,
    size: u64,
    sha256: String,
    etag: String,
}

#[cfg(not(target_arch = "wasm32"))]
const MAX_USER_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

mod upload_bytes;
mod upload_file;

impl MediaService {
    pub fn new(
        start_media_task: fn(TaskFuture) -> Option<tokio::task::JoinHandle<()>>,
        http: HttpClient,
        current_user_id: Arc<RwLock<String>>,
        upload_manifest_store: Option<Arc<dyn UploadManifestStore>>,
        media_cache_store: Option<Arc<dyn MediaCacheStore>>,
        media_cache_admin: Option<Arc<dyn MediaCacheAdmin>>,
        user_file_download_store: Option<Arc<dyn UserFileDownloadStore>>,
    ) -> Self {
        Self {
            start_media_task,
            http,
            current_user_id,
            upload_manifest_store,
            media_cache_store,
            media_cache_admin,
            user_file_download_store,
            download_cancellations: Arc::default(),
            download_publish: Arc::default(),
            access_memo: AccessMemo::default(),
            #[cfg(not(target_arch = "wasm32"))]
            cache_fills: Arc::default(),
            cache_written: None,
            #[cfg(not(target_arch = "wasm32"))]
            cache_fill_permits: Arc::new(tokio::sync::Semaphore::new(
                download::MAX_CONCURRENT_CACHE_FILLS,
            )),
        }
    }

    pub(crate) fn on_cache_write(
        mut self,
        written: impl Fn(&MediaCacheEntryVo) + Send + Sync + 'static,
    ) -> Self {
        self.cache_written = Some(Arc::new(written));
        self
    }

    pub fn http(&self) -> &HttpClient {
        &self.http
    }

    pub async fn upload_file_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let path = path.as_ref();
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::InvalidParameter, "invalid file name")
            })?
            .to_string();
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("read file metadata failed: {e}")))?;
        let size = i64::try_from(metadata.len())
            .map_err(|_| CoreSdkError::general_error("file too large"))?;
        let mime = infer_mime_type(&file_name);
        let options = options.unwrap_or_default();
        let uploaded = self
            .upload_via_direct_session(path, file_name, mime, size, options, on_progress.as_ref())
            .await?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(cache) = &self.media_cache_store
                && path.is_absolute()
                && let Some(source) = path.to_str()
                && !uploaded.file_id.trim().is_empty()
                && let Err(error) = cache
                    .remember_upload_source(&uploaded.file_id, source)
                    .await
            {
                tracing::warn!(%error, "could not remember uploaded media source");
            }
            self.cache_uploaded_file(&uploaded, path, metadata.len())
                .await;
        }
        Ok(uploaded)
    }

    pub async fn upload_image_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        validate_path_mime_prefix(path.as_ref(), "image/")?;
        let media = self
            .upload_file_from_path_with_progress(path, options, on_progress)
            .await?;
        Ok(media)
    }

    pub async fn upload_video_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        validate_path_mime_prefix(path.as_ref(), "video/")?;
        let media = self
            .upload_file_from_path_with_progress(path, options, on_progress)
            .await?;
        Ok(media)
    }

    pub async fn upload_bytes_with_progress(
        &self,
        bytes: Vec<u8>,
        file_name: String,
        mime_type: String,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let options = options.unwrap_or_default();
        let uploaded = self
            .upload_bytes_direct(&bytes, file_name, mime_type, options, on_progress.as_ref())
            .await?;
        #[cfg(not(target_arch = "wasm32"))]
        self.cache_uploaded_bytes(&uploaded, &bytes).await;
        Ok(uploaded)
    }

    pub async fn delete_file(&self, file_id: &str, hard_delete: bool) -> Result<bool> {
        let req = DeleteFileHttpRequest {
            file_id: file_id.to_string(),
            hard_delete,
        };
        let body: HttpApiResponse<DeleteFileHttpResponse> = self
            .http
            .delete_with_body("/api/v1/medias/file", &req)
            .await?;
        let data = unwrap_api_response(body, "delete file")?;
        Ok(data.success)
    }

    pub async fn get_file_url(&self, file_id: &str, expires_in: i32) -> Result<MediaAccessUrl> {
        self.get_access_url(file_id, expires_in, false, None, None)
            .await
    }

    /// 向网关申请短时直链，`download: true` 时服务端可返回 `Content-Disposition: attachment` 等（附件下载场景）。
    pub async fn get_temp_url_for_file_download(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaAccessUrl> {
        self.get_message_download_url(file_id, expires_in, None, None)
            .await
    }

    async fn get_message_download_url(
        &self,
        file_id: &str,
        expires_in: i32,
        conversation_id: Option<&str>,
        message_seq: Option<i64>,
    ) -> Result<MediaAccessUrl> {
        self.get_access_url(file_id, expires_in, true, conversation_id, message_seq)
            .await
    }

    async fn get_access_url(
        &self,
        file_id: &str,
        expires_in: i32,
        download: bool,
        conversation_id: Option<&str>,
        message_seq: Option<i64>,
    ) -> Result<MediaAccessUrl> {
        let req =
            Self::access_url_request(file_id, expires_in, download, conversation_id, message_seq)?;
        self.access_memo
            .get_or_fetch(&req, || self.request_access_url(&req))
            .await
    }

    fn access_url_request(
        file_id: &str,
        expires_in: i32,
        download: bool,
        conversation_id: Option<&str>,
        message_seq: Option<i64>,
    ) -> Result<GetFileUrlHttpRequest> {
        let fid = file_id.trim();
        if fid.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "get_temp_url_for_file_download: empty file_id",
            ));
        }
        Ok(GetFileUrlHttpRequest {
            file_id: fid.to_string(),
            expires_in,
            download,
            response_headers: HashMap::new(),
            conversation_id: conversation_id.unwrap_or_default().to_owned(),
            message_seq: message_seq.unwrap_or_default(),
        })
    }

    async fn request_access_url(
        &self,
        req: &GetFileUrlHttpRequest,
    ) -> Result<GetFileUrlHttpResponse> {
        let body = self.http.post("/api/v1/medias/file-url", req).await?;
        unwrap_api_response(body, "get file url (download)")
    }

    /// Local first: a copy this device holds (cached, or the file it uploaded) is returned at once
    /// without going online, message reference or not; revocation reaches the cache through sync
    /// (a recalled or deleted message drops its files). On a miss the gateway signs a short-lived
    /// URL, authorizing the referenced attachment when there is a reference.
    pub async fn resolve_media_access(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaResolvedAccess> {
        let fid = file_id.trim();
        if fid.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "resolve_media_access: empty file_id",
            ));
        }

        if let Some(cache) = &self.media_cache_store
            && let Some(path) = self.local_media_path(cache, fid).await?
        {
            return Ok(MediaResolvedAccess {
                source: "local".to_string(),
                local_path: Some(path),
                remote: None,
            });
        }

        let remote = self
            .get_access_url(
                fid,
                expires_in,
                false,
                reference.map(|r| r.conversation_id()),
                reference.map(|r| r.message_seq()),
            )
            .await?;
        Ok(MediaResolvedAccess {
            source: "remote".to_string(),
            local_path: None,
            remote: Some(remote),
        })
    }

    pub async fn media_cache_stats(&self) -> Result<crate::domain::MediaCacheStatsVo> {
        let admin = self.media_cache_admin.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "media cache is not configured",
            )
        })?;
        admin.media_cache_stats().await
    }

    pub async fn set_media_cache_max_bytes(&self, max_bytes: u64) -> Result<()> {
        let admin = self.media_cache_admin.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "media cache is not configured",
            )
        })?;
        admin.set_media_cache_max_bytes(max_bytes).await
    }

    pub async fn set_media_cache_root(&self, absolute_path: Option<&str>) -> Result<()> {
        let admin = self.media_cache_admin.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "media cache is not configured",
            )
        })?;
        admin.set_media_cache_root(absolute_path).await
    }

    pub async fn clear_media_cache(&self) -> Result<()> {
        let admin = self.media_cache_admin.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "media cache is not configured",
            )
        })?;
        admin.clear_media_cache().await
    }

    fn build_control_headers(&self, trace_seed: &str) -> HashMap<String, String> {
        shared_build_control_headers(trace_seed)
    }

    fn new_manifest(&self, input: NewUploadManifest<'_>) -> MediaUploadManifestVo {
        let now = now_ms();
        MediaUploadManifestVo {
            local_upload_id: random_upload_id("direct"),
            remote_upload_id: None,
            file_id: None,
            storage_upload_id: None,
            app_id: String::new(),
            user_id: input.user_id.to_string(),
            source_kind: UploadSourceKind::StableFile,
            source_locator: input.source_locator.to_string(),
            file_name: input.file_name.to_string(),
            mime_type: input.mime_type.to_string(),
            file_size: input.file_size,
            part_size: 0,
            total_parts: 0,
            transport_kind: None,
            bucket: None,
            object_key: None,
            upload_url: None,
            file_fingerprint: input.file_fingerprint.to_string(),
            head_tail_sha256: input.head_tail_sha256.to_string(),
            full_sha256: input.full_sha256,
            state: UploadManifestState::Initiating,
            last_error_code: None,
            last_error_message: None,
            expires_at_ms: None,
            created_at_ms: now,
            updated_at_ms: now,
        }
    }
}

mod ports;

fn local_path_from_media_source(source: &UploadInput) -> Result<String> {
    match &source.kind {
        UploadInputKind::Path => Ok(source.locator.clone()),
        UploadInputKind::Uri => Ok(source
            .locator
            .strip_prefix("file://")
            .unwrap_or(&source.locator)
            .to_string()),
        other => Err(CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            format!("media source kind is not supported by native MediaService: {other:?}"),
        )),
    }
}

async fn compute_file_fingerprints(path: &Path) -> Result<(String, String, Option<String>)> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|e| CoreSdkError::general_error(format!("read file metadata failed: {e}")))?;
    let file_size = metadata.len();

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| CoreSdkError::general_error(format!("open file failed: {e}")))?;

    let mut head = vec![0_u8; usize::try_from(file_size.min(1024 * 1024)).unwrap_or(0)];
    if !head.is_empty() {
        file.read_exact(&mut head)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("read file head failed: {e}")))?;
    }

    let tail_len = usize::try_from(file_size.min(1024 * 1024)).unwrap_or(0);
    let mut tail = vec![0_u8; tail_len];
    if tail_len > 0 {
        file.seek(SeekFrom::Start(file_size.saturating_sub(tail_len as u64)))
            .await
            .map_err(|e| CoreSdkError::general_error(format!("seek file tail failed: {e}")))?;
        file.read_exact(&mut tail)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("read file tail failed: {e}")))?;
    }

    let head_hash = hex::encode(Sha256::digest(&head));
    let tail_hash = hex::encode(Sha256::digest(&tail));
    let head_tail_sha256 = hex::encode(Sha256::digest(
        format!("{head_hash}:{tail_hash}:{file_size}").as_bytes(),
    ));
    let fingerprint = hex::encode(Sha256::digest(
        format!("{file_size}:{head_hash}:{tail_hash}").as_bytes(),
    ));

    Ok((fingerprint, head_tail_sha256, None))
}

async fn read_part_bytes(path: &Path, offset: u64, size: u64) -> Result<Vec<u8>> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| CoreSdkError::general_error(format!("open file failed: {e}")))?;
    file.seek(SeekFrom::Start(offset))
        .await
        .map_err(|e| CoreSdkError::general_error(format!("seek file failed: {e}")))?;
    let mut data = vec![
        0_u8;
        usize::try_from(size)
            .map_err(|_| CoreSdkError::general_error("part too large"))?
    ];
    file.read_exact(&mut data)
        .await
        .map_err(|e| CoreSdkError::general_error(format!("read file part failed: {e}")))?;
    Ok(data)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn emit_progress(on_progress: Option<&UploadProgressCallback>, progress: UploadProgress) {
    if let Some(cb) = on_progress {
        cb(progress);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod download;

/// 上传后进缓存时记下的 MIME：上传结果里的类型（非通用二进制时）→ 文件名后缀 → 文件头。
#[cfg(not(target_arch = "wasm32"))]
fn uploaded_media_mime(declared: &str, file_name: &str, head: &[u8]) -> String {
    media_mime_of(&format!("/{file_name}"), Some(declared.trim()), head)
}

#[cfg(not(target_arch = "wasm32"))]
fn sanitize_user_download_file_name(name: &str) -> String {
    let base = name
        .trim()
        .rsplit(['/', '\\'])
        .find(|segment| !segment.trim().is_empty())
        .map(str::trim)
        .unwrap_or("");
    if base.is_empty() {
        return "download".to_string();
    }
    let sanitized = base
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '?' | '%' | '*' | ':' | '|' | '"' | '<' | '>') {
                '_'
            } else {
                ch
            }
        })
        .take(200)
        .collect::<String>();
    let sanitized = sanitized.trim_matches([' ', '.']).to_string();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return "download".to_string();
    }
    if is_windows_reserved_file_name(&sanitized) {
        return format!("{sanitized}_");
    }
    sanitized
}

#[cfg(not(target_arch = "wasm32"))]
fn is_windows_reserved_file_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_user_download_source_path(raw: &str) -> std::path::PathBuf {
    let t = raw.trim();
    if t.to_lowercase().starts_with("file:")
        && let Ok(u) = url::Url::parse(t)
        && let Ok(pb) = u.to_file_path()
    {
        return pb;
    }
    PathBuf::from(t)
}

#[cfg(not(target_arch = "wasm32"))]
async fn checked_user_download_destination(dir: &Path, file_name: &str) -> Result<PathBuf> {
    let dest = unique_user_download_destination(dir, file_name).await?;
    ensure_user_download_destination_in_dir(dir, dest)
}

#[cfg(not(target_arch = "wasm32"))]
fn ensure_user_download_destination_in_dir(dir: &Path, dest: PathBuf) -> Result<PathBuf> {
    if dest.starts_with(dir) && dest.parent().is_some_and(|parent| parent == dir) {
        Ok(dest)
    } else {
        Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "download destination escapes user download directory",
        ))
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn unique_user_download_destination(dir: &Path, file_name: &str) -> Result<PathBuf> {
    let dest = dir.join(file_name);
    if !download_destination_exists(&dest).await? {
        return Ok(dest);
    }
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for i in 1..10_000 {
        let candidate = dir.join(format!("{stem} ({i}){ext}"));
        if !download_destination_exists(&candidate).await? {
            return Ok(candidate);
        }
    }
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(dir.join(format!("{stem}_{t}{ext}")))
}

#[cfg(not(target_arch = "wasm32"))]
async fn download_destination_exists(path: &Path) -> Result<bool> {
    match tokio::fs::symlink_metadata(path).await {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(CoreSdkError::general_error(format!(
            "check download destination failed: {error}"
        ))),
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/infrastructure/platform/media/native_file_service/user_download_policy_tests.rs"]
mod user_download_policy_tests;

/// 选择用于下载/展示的 HTTP 地址。
///
/// `flare-media` 对私有对象：`url` 为 S3 预签名链接，`cdn_url` 常为 `cdn_base + object_path`（无签名）。
/// 因此 `url` 是权威访问地址，`cdn_url` 只作为后备展示 hint。
fn pick_download_url(access: &MediaAccessUrl) -> &str {
    let u = access.url.trim();
    if !u.is_empty() {
        return u;
    }
    access.cdn_url.as_deref().unwrap_or("").trim()
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/platform/media/native_file_service/media_access_url_selection_tests.rs"]
mod media_access_url_selection_tests;

/// 下载来的文件的 MIME：响应头（非通用二进制时）→ URL 后缀 → 文件头。
#[cfg(not(target_arch = "wasm32"))]
fn media_mime_of(url: &str, content_type: Option<&str>, head: &[u8]) -> String {
    if let Some(ct) = content_type.filter(|ct| {
        !ct.is_empty() && *ct != "application/octet-stream" && *ct != "binary/octet-stream"
    }) {
        return ct.to_string();
    }
    infer_mime_from_url_or_octet_stream(url, head)
}

fn infer_mime_from_url_or_octet_stream(url: &str, bytes: &[u8]) -> String {
    let path = url.split('?').next().unwrap_or(url);
    if let Some(idx) = path.rfind('/') {
        let name = &path[idx + 1..];
        if name.contains('.') {
            return infer_mime_type(name);
        }
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return "image/jpeg".to_string();
    }
    if bytes.len() >= 8 && bytes[..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
        return "image/png".to_string();
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp".to_string();
    }
    if bytes.len() >= 4 && &bytes[..4] == b"GIF8" {
        return "image/gif".to_string();
    }
    if bytes.len() >= 4 && &bytes[..4] == b"%PDF" {
        return "application/pdf".to_string();
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return if &bytes[8..10] == b"qt" {
            "video/quicktime".to_string()
        } else {
            "video/mp4".to_string()
        };
    }
    if bytes.len() >= 4 && bytes[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return "video/webm".to_string();
    }
    "application/octet-stream".to_string()
}

fn validate_path_mime_prefix(path: &Path, expected_prefix: &str) -> Result<()> {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| CoreSdkError::localized(ErrorCode::InvalidParameter, "invalid file name"))?;
    let mime = infer_mime_type(file_name);
    if !mime.starts_with(expected_prefix) {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            format!("expected {expected_prefix} mime type, got {mime}"),
        ));
    }
    Ok(())
}

fn infer_mime_type(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg".to_string()
    } else if lower.ends_with(".png") {
        "image/png".to_string()
    } else if lower.ends_with(".gif") {
        "image/gif".to_string()
    } else if lower.ends_with(".webp") {
        "image/webp".to_string()
    } else if lower.ends_with(".mp4") {
        "video/mp4".to_string()
    } else if lower.ends_with(".webm") {
        "video/webm".to_string()
    } else if lower.ends_with(".mp3") {
        "audio/mpeg".to_string()
    } else if lower.ends_with(".wav") {
        "audio/wav".to_string()
    } else if lower.ends_with(".aac") {
        "audio/aac".to_string()
    } else if lower.ends_with(".pdf") {
        "application/pdf".to_string()
    } else {
        "application/octet-stream".to_string()
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/platform/media/native_file_service/tests.rs"]
mod tests;

#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/infrastructure/platform/media/native_file_service/download_and_cache_tests.rs"]
mod download_and_cache_tests;
