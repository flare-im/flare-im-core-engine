use super::*;
use crate::infrastructure::platform::media::public_cache_key;
use std::collections::hash_map::Entry;

/// How many different files `cache_remote_media` downloads at once.
pub(super) const MAX_CONCURRENT_CACHE_FILLS: usize = 4;

struct ActiveDownload {
    transfers: Arc<Mutex<HashMap<String, CancellationToken>>>,
    key: String,
    cancellation: CancellationToken,
}

#[derive(Clone)]
struct DownloadDestination {
    directory: PathBuf,
    record_store: Option<Arc<dyn UserFileDownloadStore>>,
}

impl ActiveDownload {
    fn start(
        transfers: &Arc<Mutex<HashMap<String, CancellationToken>>>,
        key: &str,
    ) -> Result<Self> {
        let mut active = transfers.lock().map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::InternalError,
                "active download registry lock failed",
            )
        })?;
        match active.entry(key.to_owned()) {
            Entry::Occupied(_) => Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "download already active",
            )),
            Entry::Vacant(slot) => {
                let cancellation = CancellationToken::new();
                slot.insert(cancellation.clone());
                Ok(Self {
                    transfers: transfers.clone(),
                    key: key.to_owned(),
                    cancellation,
                })
            }
        }
    }
}

impl Drop for ActiveDownload {
    fn drop(&mut self) {
        self.transfers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.key);
    }
}

pub(super) type CacheFills = Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;

/// Holds the per-file cache lock; the last holder removes the file's entry.
struct CacheFillSlot {
    fills: CacheFills,
    fid: String,
    _guard: tokio::sync::OwnedMutexGuard<()>,
}

impl CacheFillSlot {
    async fn acquire(fills: &CacheFills, fid: &str) -> Self {
        let lock = fills
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(fid.to_owned())
            .or_default()
            .clone();
        Self {
            fills: fills.clone(),
            fid: fid.to_owned(),
            _guard: lock.lock_owned().await,
        }
    }
}

impl Drop for CacheFillSlot {
    fn drop(&mut self) {
        let mut fills = self
            .fills
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The map and this guard hold the lock; more holders means a caller is waiting.
        if fills
            .get(&self.fid)
            .is_some_and(|l| Arc::strong_count(l) <= 2)
        {
            fills.remove(&self.fid);
        }
    }
}

fn prepare_user_download(request: UserFileDownloadRequest) -> Result<UserFileDownloadRequest> {
    let UserFileDownloadRequest {
        download_key,
        display_file_name,
        source_path,
        source_http_url,
        remote_file_id,
        message_conversation_id,
        message_seq,
        expires_in,
        on_progress,
        target_directory,
        require_image,
    } = request;
    let non_empty = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let source_path = non_empty(source_path);
    let source_http_url = non_empty(source_http_url);
    let remote_file_id = non_empty(remote_file_id);
    if message_conversation_id.is_some() || message_seq.is_some() {
        let valid = matches!((&message_conversation_id, message_seq), (Some(conversation), Some(seq))
            if !conversation.is_empty() && conversation.len() <= 128 && conversation.trim() == conversation && (1..i64::MAX).contains(&seq));
        if !valid || remote_file_id.is_none() || source_path.is_some() || source_http_url.is_some()
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "invalid message-bound file download reference",
            ));
        }
    }
    if source_path.is_none() && source_http_url.is_none() && remote_file_id.is_none() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "provide source_path, source_http_url, or remote_file_id",
        ));
    }
    if let Some(url) = &source_http_url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "source_http_url must be http(s)",
        ));
    }
    let key = non_empty(Some(download_key))
        .or_else(|| remote_file_id.clone())
        .or_else(|| source_http_url.clone())
        .or_else(|| source_path.clone())
        .unwrap_or_default();
    let wanted_name = non_empty(Some(display_file_name)).unwrap_or_else(|| {
        source_path
            .as_deref()
            .or(source_http_url
                .as_deref()
                .map(|u| u.split('?').next().unwrap_or(u)))
            .and_then(|s| s.rsplit(['/', '\\']).find(|seg| !seg.is_empty()))
            .map(str::to_string)
            .or_else(|| remote_file_id.clone())
            .unwrap_or_else(|| "download".to_string())
    });
    Ok(UserFileDownloadRequest {
        download_key: key,
        display_file_name: wanted_name,
        source_path,
        source_http_url,
        remote_file_id,
        message_conversation_id,
        message_seq,
        expires_in,
        on_progress,
        target_directory,
        require_image,
    })
}

impl MediaService {
    /// 取消进行中的「下载到用户下载目录」任务（与 `download_key` 对应）。
    pub fn cancel_user_file_download(&self, download_key: &str) -> bool {
        let k = download_key.trim();
        if k.is_empty() {
            return false;
        }
        let Ok(g) = self.download_cancellations.lock() else {
            return false;
        };
        g.get(k).map(CancellationToken::cancel).is_some()
    }

    pub async fn user_download_get_subfolder(&self) -> Result<String> {
        let store = self.user_file_download_store.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "user file download store is not configured",
            )
        })?;
        store.get_download_subfolder().await
    }

    pub async fn user_download_set_subfolder(&self, name: &str) -> Result<()> {
        let store = self.user_file_download_store.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "user file download store is not configured",
            )
        })?;
        store.set_download_subfolder(name).await
    }

    /// Returns the saved path while the file is still present. A subsequent download replaces
    /// a stale record after the new file is committed.
    pub async fn user_download_get_saved_path(&self, download_key: &str) -> Result<Option<String>> {
        if let Some(cache) = &self.media_cache_store
            && let Some(source) = cache.upload_source(download_key).await?
        {
            if tokio::fs::metadata(&source)
                .await
                .is_ok_and(|info| info.is_file())
            {
                return Ok(Some(source));
            }
            if let Some(path) = cache.cached_file_path(download_key).await? {
                return Ok(Some(path));
            }
        }
        let store = self.user_file_download_store.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "user file download store is not configured",
            )
        })?;
        let Some(path) = store.get_saved_path(download_key).await? else {
            return Ok(None);
        };
        Ok(tokio::fs::metadata(&path)
            .await
            .is_ok_and(|metadata| metadata.is_file())
            .then_some(path))
    }

    pub(super) async fn local_media_path(
        &self,
        cache: &Arc<dyn MediaCacheStore>,
        file_id: &str,
    ) -> Result<Option<String>> {
        if let Some(entry) = cache.get_cached(file_id).await? {
            return Ok(Some(entry.local_path));
        }
        let Some(source) = cache.upload_source(file_id).await? else {
            return Ok(None);
        };
        Ok(tokio::fs::metadata(&source)
            .await
            .is_ok_and(|info| info.is_file())
            .then_some(source))
    }

    pub async fn user_download_delete_record(&self, download_key: &str) -> Result<()> {
        let store = self.user_file_download_store.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "user file download store is not configured",
            )
        })?;
        store.delete_download_record(download_key).await
    }

    pub(super) fn download_store(&self) -> Result<&Arc<dyn UserFileDownloadStore>> {
        self.user_file_download_store.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "user file download store is not configured",
            )
        })
    }

    /// 平台默认下载目录（含子文件夹）：平台约定的「下载」根 → 不可用时退到本地库同级的 `downloads`。
    pub(super) async fn default_download_directory(
        &self,
        store: &Arc<dyn UserFileDownloadStore>,
    ) -> Result<(PathBuf, String)> {
        let subfolder = store.get_download_subfolder().await?;
        let fallback = store
            .fallback_download_root()
            .unwrap_or_else(|| std::env::temp_dir().join("flare-downloads"));
        let root = platform_default_download_root().unwrap_or_else(|| fallback.clone());
        Ok((root.join(subfolder.trim()), subfolder))
    }

    /// 「下载位置」：实际生效目录、平台默认目录、用户自选目录。
    pub async fn user_download_get_directory(&self) -> Result<UserDownloadDirectoryVo> {
        let store = self.download_store()?;
        let (default_dir, subfolder) = self.default_download_directory(store).await?;
        let custom = store.get_download_directory().await?;
        let directory = custom
            .clone()
            .unwrap_or_else(|| default_dir.to_string_lossy().into_owned());
        Ok(UserDownloadDirectoryVo {
            directory,
            default_directory: default_dir.to_string_lossy().into_owned(),
            is_custom: custom.is_some(),
            custom_directory: custom,
            subfolder,
        })
    }

    /// 设置用户自选的下载目录（绝对路径，必须可写）；`None` 或空串回到平台默认目录。
    pub async fn user_download_set_directory(
        &self,
        directory: Option<&str>,
    ) -> Result<UserDownloadDirectoryVo> {
        let store = self.download_store()?;
        match directory.map(str::trim).filter(|d| !d.is_empty()) {
            None => store.set_download_directory(None).await?,
            Some(raw) => {
                let dir = resolve_user_download_source_path(raw);
                ensure_writable_dir(&dir).await?;
                store
                    .set_download_directory(Some(&dir.to_string_lossy()))
                    .await?;
            }
        }
        self.user_download_get_directory().await
    }

    /// 这次保存实际写入的目录：自选目录（必须可写，否则报错让用户重选）；
    /// 否则平台默认目录，默认目录不可写时退到兜底目录。
    pub(super) async fn effective_download_directory(
        &self,
        store: &Arc<dyn UserFileDownloadStore>,
    ) -> Result<PathBuf> {
        if let Some(custom) = store.get_download_directory().await? {
            let dir = PathBuf::from(custom);
            ensure_writable_dir(&dir).await?;
            return Ok(dir);
        }
        let (default_dir, subfolder) = self.default_download_directory(store).await?;
        if ensure_writable_dir(&default_dir).await.is_ok() {
            return Ok(default_dir);
        }
        let fallback = store
            .fallback_download_root()
            .unwrap_or_else(|| std::env::temp_dir().join("flare-downloads"))
            .join(subfolder.trim());
        ensure_writable_dir(&fallback).await?;
        Ok(fallback)
    }

    /// 将文件保存到「下载位置」，并写入 SQLite `user_file_download`。返回保存后的路径。
    pub async fn download_file_to_user_downloads_folder(
        &self,
        request: UserFileDownloadRequest,
    ) -> Result<String> {
        self.download_to_user_directory(request)
            .await
            .map(|saved| saved.path)
    }

    /// 将文件保存到「下载位置」（用户自选目录或平台默认目录），并写入 SQLite `user_file_download`。
    ///
    /// 来源优先级：`source_path` → 本地媒体缓存（按 `remote_file_id`）→ `source_http_url`
    /// → `remote_file_id`（经网关取附件直链）。先写同目录下的隐藏临时文件，完成后改名；
    /// 失败或取消时不留半截文件。远端图片保存后顺带进媒体缓存。
    pub async fn download_to_user_directory(
        &self,
        request: UserFileDownloadRequest,
    ) -> Result<UserFileDownloadResultVo> {
        let request = prepare_user_download(request)?;
        self.start_user_download(request, None).await
    }

    pub(super) async fn download_message_media(
        &self,
        requests: Vec<UserFileDownloadRequest>,
        target_directory: Option<String>,
    ) -> Result<Vec<UserFileDownloadResultVo>> {
        let destination = self
            .download_destination(target_directory.as_deref())
            .await?;
        let mut saved = Vec::with_capacity(requests.len());
        for request in requests {
            let request = prepare_user_download(request)?;
            saved.push(
                self.start_user_download(request, Some(destination.clone()))
                    .await?,
            );
        }
        Ok(saved)
    }

    async fn download_destination(
        &self,
        target_directory: Option<&str>,
    ) -> Result<DownloadDestination> {
        if let Some(target) = target_directory {
            let dir = Path::new(target);
            if !dir.is_absolute() || target.contains('\0') {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "targetDirectory must be an absolute native path",
                ));
            }
            let directory = tokio::fs::canonicalize(dir).await.map_err(|_| {
                CoreSdkError::localized(
                    ErrorCode::PermissionDenied,
                    "targetDirectory is not accessible",
                )
            })?;
            ensure_writable_dir(&directory).await?;
            return Ok(DownloadDestination {
                directory,
                record_store: None,
            });
        }
        let store = self.download_store()?.clone();
        let directory = self.effective_download_directory(&store).await?;
        Ok(DownloadDestination {
            directory,
            record_store: Some(store),
        })
    }

    async fn start_user_download(
        &self,
        request: UserFileDownloadRequest,
        destination: Option<DownloadDestination>,
    ) -> Result<UserFileDownloadResultVo> {
        let active = ActiveDownload::start(&self.download_cancellations, &request.download_key)?;
        // A caller can drop its future on logout. The worker owns the staged file
        // and finishes cancellation cleanup before releasing this key.
        let _cancel_on_drop = active.cancellation.clone().drop_guard();
        let service = self.clone();
        let (complete, result) = tokio::sync::oneshot::channel();
        let task = (self.start_media_task)(Box::pin(async move {
            let saved = async {
                let destination = match destination {
                    Some(resolved) => resolved,
                    None => {
                        service
                            .download_destination(request.target_directory.as_deref())
                            .await?
                    }
                };
                if active.cancellation.is_cancelled() {
                    return Err(cancelled_error());
                }
                service
                    .save_user_download(&request, destination, &active.cancellation)
                    .await
            }
            .await;
            drop(active);
            // The receiver may already have left after cancelling the transfer.
            let _ = complete.send(saved);
        }));
        if task.is_none() {
            return Err(CoreSdkError::localized(
                ErrorCode::InternalError,
                "download worker unavailable",
            ));
        }
        result.await.map_err(|_| {
            CoreSdkError::localized(ErrorCode::InternalError, "download worker stopped")
        })?
    }

    async fn save_user_download(
        &self,
        request: &UserFileDownloadRequest,
        destination: DownloadDestination,
        cancellation: &CancellationToken,
    ) -> Result<UserFileDownloadResultVo> {
        let key = &request.download_key;
        let wanted_name = &request.display_file_name;
        let source_path = &request.source_path;
        let remote_file_id = &request.remote_file_id;
        let DownloadDestination {
            directory: dir,
            record_store,
        } = destination;
        let safe_name = sanitize_user_download_file_name(wanted_name);
        let tmp = download_temp_path(&dir);

        let cached = match (remote_file_id, &self.media_cache_store) {
            (Some(fid), Some(cache)) if source_path.is_none() => cache.get_cached(fid).await?,
            _ => None,
        };
        let (written, from_cache, fetched_url) = self
            .transfer_user_download(request, &tmp, cancellation, cached.as_ref())
            .await?;
        if cancellation.is_cancelled() {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(cancelled_error());
        }

        let head = read_head(&tmp, if request.require_image { 4096 } else { 16 }).await;
        let (mime, final_name) = if request.require_image {
            let Some((mime, extension)) = downloaded_image_type(&head) else {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "downloaded bytes are not a recognized image",
                ));
            };
            let file_name = Path::new(&safe_name).with_extension(extension);
            (mime.to_owned(), file_name.to_string_lossy().into_owned())
        } else {
            let mime = cached
                .as_ref()
                .map(|hit| hit.mime_type.clone())
                .filter(|m| !m.is_empty() && m != "application/octet-stream")
                .unwrap_or_else(|| {
                    let origin = fetched_url
                        .as_deref()
                        .or(source_path.as_deref())
                        .unwrap_or("");
                    media_mime_of(origin, written.content_type.as_deref(), &head)
                });
            // 图片、视频通常没有文件名：名字没扩展名就按类型补上，否则存下来的文件打不开。
            let final_name = match extension_for_mime(&mime) {
                Some(ext) if Path::new(&safe_name).extension().is_none() => {
                    format!("{safe_name}.{ext}")
                }
                _ => safe_name.clone(),
            };
            (mime, final_name)
        };
        let dest = self
            .publish_user_download(&dir, &final_name, &tmp, cancellation)
            .await?;

        // 远端来的图片顺带进缓存：之后显示与再次保存都不再走网络。
        if let (Some(_), Some(fid), Some(cache)) =
            (&fetched_url, remote_file_id, &self.media_cache_store)
            && written.size <= AUTO_CACHE_MAX_ENTRY_BYTES
            && mime.starts_with("image/")
        {
            // The saved download is already usable if the optional cache copy fails.
            let _ = cache.put_file(fid, &dest, &mime, false).await;
        }

        let path_str = dest.to_string_lossy().into_owned();
        let file_name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| safe_name.clone());
        if let Some(store) = record_store {
            store
                .save_download_record(key, &path_str, wanted_name)
                .await?;
        }
        Ok(UserFileDownloadResultVo {
            path: path_str,
            directory: dir.to_string_lossy().into_owned(),
            file_name,
            size_bytes: written.size,
            from_cache,
            download_key: key.clone(),
        })
    }

    async fn publish_user_download(
        &self,
        dir: &Path,
        file_name: &str,
        tmp: &Path,
        cancellation: &CancellationToken,
    ) -> Result<PathBuf> {
        // Serialize destination selection and publish for downloads sharing this service.
        let _publish = self.download_publish.lock().await;
        let result = async {
            let dest = checked_user_download_destination(dir, file_name).await?;
            if cancellation.is_cancelled() {
                return Err(cancelled_error());
            }
            tokio::fs::rename(tmp, &dest).await.map_err(|e| {
                CoreSdkError::general_error(format!("save downloaded file failed: {e}"))
            })?;
            Ok(dest)
        }
        .await;
        if result.is_err() {
            // Best-effort cleanup, keeping the original publish failure.
            let _ = tokio::fs::remove_file(tmp).await;
        }
        result
    }

    async fn transfer_user_download(
        &self,
        request: &UserFileDownloadRequest,
        tmp: &Path,
        cancellation: &CancellationToken,
        cached: Option<&MediaCacheEntryVo>,
    ) -> Result<(WrittenFile, bool, Option<String>)> {
        let progress = request.on_progress.as_ref();
        let mut from_cache = false;
        let mut fetched_url: Option<String> = None;
        let written: WrittenFile = if let Some(p) = &request.source_path {
            let src = resolve_user_download_source_path(p);
            copy_file_to(
                &src,
                tmp,
                MAX_USER_DOWNLOAD_BYTES,
                Some(cancellation),
                progress,
            )
            .await?
        } else if let Some(hit) = cached {
            from_cache = true;
            copy_file_to(
                Path::new(&hit.local_path),
                tmp,
                MAX_USER_DOWNLOAD_BYTES,
                Some(cancellation),
                progress,
            )
            .await?
        } else {
            let url = match (&request.source_http_url, &request.remote_file_id) {
                (Some(u), _) => u.clone(),
                (None, Some(fid)) => {
                    let access = self
                        .get_message_download_url(
                            fid,
                            request.expires_in,
                            request.message_conversation_id.as_deref(),
                            request.message_seq,
                        )
                        .await?;
                    let u = pick_download_url(&access).to_string();
                    if u.is_empty() {
                        return Err(CoreSdkError::localized(
                            ErrorCode::GeneralError,
                            "empty download url from gateway",
                        ));
                    }
                    u
                }
                (None, None) => unreachable!("checked above"),
            };
            let w = stream_http_to_file(
                self.http.get_response_direct_url(&url, false),
                tmp,
                MAX_USER_DOWNLOAD_BYTES,
                Some(cancellation),
                progress,
            )
            .await?;
            fetched_url = Some(url);
            w
        };
        Ok((written, from_cache, fetched_url))
    }

    /// Writes `file_id` into the local cache and returns the entry (the command half of
    /// media access; `resolve_media_access` only reads).
    ///
    /// - A cache hit returns at once without going online. A miss downloads from a URL the
    ///   gateway signs, authorizing the referenced attachment when there is a reference.
    /// - One download per file at a time: concurrent callers wait for it, then get the cached
    ///   entry; at most [`MAX_CONCURRENT_CACHE_FILLS`] files download at once.
    /// - Same rule as caching on display always had: any type, one entry at most
    ///   [`AUTO_CACHE_MAX_ENTRY_BYTES`] (32 MiB); a larger file fails with `ResourceExhausted`
    ///   and is not cached, so one long video cannot evict a whole screen of pictures.
    pub async fn cache_remote_media(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaCacheEntryVo> {
        let fid = file_id.trim();
        if fid.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "cache_remote_media: empty file_id",
            ));
        }
        self.fill_cache(fid, reference.is_some(), async {
            let access = if let Some(reference) = reference {
                // A new fill must reauthorize the message and sign a fresh URL after a failed GET.
                let request = Self::access_url_request(
                    fid,
                    expires_in,
                    false,
                    Some(reference.conversation_id()),
                    Some(reference.message_seq()),
                )?;
                let answer = self.request_access_url(&request).await?;
                MediaAccessUrl {
                    url: answer.url,
                    cdn_url: answer.cdn_url,
                }
            } else {
                self.get_file_url(fid, expires_in).await?
            };
            let url = pick_download_url(&access);
            if url.is_empty() {
                return Err(CoreSdkError::localized(
                    ErrorCode::GeneralError,
                    "cache_remote_media: empty download url",
                ));
            }
            Ok(url.to_owned())
        })
        .await
    }

    /// Writes the file at a stable public address of this deployment into the cache, keyed by
    /// that address; a hit returns without going online. Any other address is refused
    /// ([`public_cache_key`]).
    pub async fn cache_public_url(&self, url: &str) -> Result<MediaCacheEntryVo> {
        let key = public_cache_key(&self.http, url).await?;
        self.fill_cache(&key, false, async { Ok(key.clone()) })
            .await
    }

    /// The cached copy of `key`, downloaded from the address `download_url` gives (asked only
    /// on a miss) at most once at a time per key and a few keys at a time.
    async fn fill_cache(
        &self,
        key: &str,
        retryable_status: bool,
        download_url: impl std::future::Future<Output = Result<String>>,
    ) -> Result<MediaCacheEntryVo> {
        let cache = self.media_cache_store.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "media cache store is not configured",
            )
        })?;
        if let Some(hit) = cache.get_cached(key).await? {
            return Ok(hit);
        }
        let _slot = CacheFillSlot::acquire(&self.cache_fills, key).await;
        // A caller that held the slot before us may have just filled it.
        if let Some(hit) = cache.get_cached(key).await? {
            return Ok(hit);
        }
        let _permit = self.cache_fill_permits.acquire().await.map_err(|_| {
            CoreSdkError::localized(ErrorCode::InternalError, "media cache fill closed")
        })?;
        let url = download_url.await?;
        // Use the SDK's configured TLS client, not the UI's system trust.
        let entry = fill_cache_from_url(
            &self.http,
            cache,
            key,
            &url,
            retryable_status,
            AUTO_CACHE_MAX_ENTRY_BYTES,
            media_mime_of,
        )
        .await?;
        if let Some(written) = &self.cache_written {
            written(&entry);
        }
        Ok(entry)
    }

    /// 上传成功后把发送方手里的源文件按上传得到的 `file_id` **复制**进媒体缓存（原文件留在原处）。
    ///
    /// 消息内容上传后只剩 `file_id`：不进缓存的话，气泡解析时拿到的是远端地址，还会在后台把
    /// 发送方磁盘上本来就有的文件再下载一遍 —— 慢网下自己刚发的图要空白好几分钟。
    ///
    /// 规则与显示时自动缓存一致：任何类型、单个不超过 [`AUTO_CACHE_MAX_ENTRY_BYTES`]；
    /// 更大的（长视频、大附件）不进缓存，免得一个文件把缓存里的图片整批挤出去。
    /// 写缓存失败只记日志，绝不让上传 / 发送失败。
    pub(super) async fn cache_uploaded_file(
        &self,
        uploaded: &UploadedMedia,
        path: &Path,
        size: u64,
    ) {
        let Some((cache, fid)) = self.uploaded_cache_target(uploaded, size) else {
            return;
        };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let head = read_head(path, 16).await;
        let mime = uploaded_media_mime(&uploaded.mime_type, name, &head);
        if let Err(e) = cache.put_file(fid, path, &mime, false).await {
            tracing::warn!(file_id = %fid, error = %e, "caching uploaded media failed; upload unaffected");
        }
        for public_key in self.uploaded_public_cache_keys(uploaded, fid).await {
            match cache.put_file(&public_key, path, &mime, false).await {
                Ok(entry) => {
                    if let Some(written) = &self.cache_written {
                        written(&entry);
                    }
                }
                Err(e) => {
                    tracing::warn!(key = %public_key, error = %e, "caching uploaded public media failed; upload unaffected");
                }
            }
        }
    }

    /// [`Self::cache_uploaded_file`] 的字节版（`data:` 来源、`upload_bytes`）。
    pub(super) async fn cache_uploaded_bytes(&self, uploaded: &UploadedMedia, bytes: &[u8]) {
        let Some((cache, fid)) = self.uploaded_cache_target(uploaded, bytes.len() as u64) else {
            return;
        };
        let head = &bytes[..bytes.len().min(16)];
        let mime = uploaded_media_mime(&uploaded.mime_type, &uploaded.file_name, head);
        if let Err(e) = cache.put_bytes(fid, bytes, &mime).await {
            tracing::warn!(file_id = %fid, error = %e, "caching uploaded media failed; upload unaffected");
        }
        for public_key in self.uploaded_public_cache_keys(uploaded, fid).await {
            match cache.put_bytes(&public_key, bytes, &mime).await {
                Ok(entry) => {
                    if let Some(written) = &self.cache_written {
                        written(&entry);
                    }
                }
                Err(e) => {
                    tracing::warn!(key = %public_key, error = %e, "caching uploaded public media failed; upload unaffected");
                }
            }
        }
    }

    async fn uploaded_public_cache_keys(&self, uploaded: &UploadedMedia, fid: &str) -> Vec<String> {
        let mut keys = Vec::new();
        for candidate in [uploaded.url.as_deref(), uploaded.cdn_url.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Ok(key) =
                crate::infrastructure::platform::media::public_cache_key(&self.http, candidate)
                    .await
                && key != fid
                && !keys.contains(&key)
            {
                keys.push(key);
            }
        }
        keys
    }

    pub(super) fn uploaded_cache_target<'a>(
        &'a self,
        uploaded: &'a UploadedMedia,
        size: u64,
    ) -> Option<(&'a Arc<dyn MediaCacheStore>, &'a str)> {
        let cache = self.media_cache_store.as_ref()?;
        let fid = uploaded.file_id.trim();
        if fid.is_empty() {
            return None;
        }
        if size > AUTO_CACHE_MAX_ENTRY_BYTES {
            tracing::debug!(file_id = %fid, size, "uploaded media over the per-entry cache limit; not cached");
            return None;
        }
        Some((cache, fid))
    }
}
