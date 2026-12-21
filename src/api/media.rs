use std::{path::Path, sync::Arc};

use super::IMClient;
use crate::application::commands::media::operations::MediaOperations;
use crate::domain::media::port::UploadInput;
use crate::domain::{
    MediaAccessUrl, MediaCacheEntryVo, MediaCacheStatsVo, MediaResolvedAccess, RenderableMedia,
    UploadOptions, UploadedMedia,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::{media::cache_watch::CacheWatchApi, session::AccountSnapshot};

pub use crate::application::commands::media::copyable_image::{
    CopyableImageRequest, CopyableImageResponse,
};
pub use crate::application::queries::media::attachments::PlanAttachmentsRequest;
pub use crate::domain::media::port::MessageMediaReference;
pub use crate::domain::media::{
    AttachmentCandidate, AttachmentMessageKind, AttachmentPlan, AttachmentRejectionCode,
    AttachmentSource, MAX_ATTACHMENT_HEADER_BYTES,
};
pub use crate::domain::{
    FileDownloadProgress, FileDownloadProgressCallback, UploadPhase, UploadProgress,
    UploadProgressCallback,
};
#[cfg(not(target_arch = "wasm32"))]
pub use crate::domain::{
    UserDownloadDirectoryVo, UserFileDownloadRequest, UserFileDownloadResultVo,
};

#[derive(Clone)]
pub struct MediaApi(Arc<MediaOperations>, CacheWatchApi);

impl MediaApi {
    /// Group and validate attachments in input order using their supplied headers.
    pub async fn plan_attachments(
        &self,
        request: PlanAttachmentsRequest,
    ) -> Result<AttachmentPlan> {
        Ok(crate::application::queries::media::attachments::plan_attachments(request))
    }

    /// Prepare one visible stored picture as PNG.
    pub async fn copyable_image(
        &self,
        request: CopyableImageRequest,
    ) -> Result<CopyableImageResponse> {
        self.0.copyable_image(request).await
    }

    pub async fn upload_recovery(
        &self,
        source_kind: &str,
    ) -> Result<crate::domain::media::MediaUploadRecovery> {
        self.0.upload_recovery(source_kind).await
    }

    pub async fn resolve_attachment(
        &self,
        request: crate::domain::media::ResolveAttachmentRequest,
    ) -> Result<MediaAccessUrl> {
        self.0.access.resolve_attachment(request).await
    }

    /// Use the transfer handle for a standalone upload or the client message ID for a queued upload.
    /// The same handle may be reused after the previous attempt returns.
    pub async fn cancel_upload(&self, transfer_id: &str) -> Result<bool> {
        self.0.cancel_upload(transfer_id).await
    }

    /// One cancel for any transfer: an upload's `UploadOptions.transfer_id`, or a saved
    /// download's `download_key`. A cancelled download removes its temporary file and
    /// never publishes a partial file. Returns whether a running transfer was found.
    pub async fn cancel_transfer(&self, transfer_id: &str) -> Result<bool> {
        self.0.cancel_transfer(transfer_id).await
    }

    pub async fn upload_file_from_path(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
    ) -> Result<UploadedMedia> {
        self.0.upload_file_from_path(path, options).await
    }

    pub async fn upload_file_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.0
            .upload_file_from_path_with_progress(path, options, on_progress)
            .await
    }

    pub async fn upload_source(
        &self,
        source: UploadInput,
        options: Option<UploadOptions>,
    ) -> Result<UploadedMedia> {
        self.0.upload_source(source, options).await
    }

    pub async fn upload_source_with_progress(
        &self,
        source: UploadInput,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.0
            .upload_source_with_progress(source, options, on_progress)
            .await
    }

    pub async fn upload_bytes(
        &self,
        bytes: Vec<u8>,
        file_name: impl Into<String>,
        mime_type: impl Into<String>,
        options: Option<UploadOptions>,
    ) -> Result<UploadedMedia> {
        self.0
            .upload_bytes(bytes, file_name, mime_type, options)
            .await
    }

    pub async fn upload_bytes_with_progress(
        &self,
        bytes: Vec<u8>,
        file_name: impl Into<String>,
        mime_type: impl Into<String>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.0
            .upload_bytes_with_progress(bytes, file_name, mime_type, options, on_progress)
            .await
    }

    pub async fn upload_image_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.0
            .upload_image_from_path_with_progress(path, options, on_progress)
            .await
    }

    pub async fn upload_video_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.0
            .upload_video_from_path_with_progress(path, options, on_progress)
            .await
    }

    pub async fn delete_file(&self, file_id: &str, hard_delete: bool) -> Result<bool> {
        self.0.delete_file(file_id, hard_delete).await
    }

    pub async fn get_file_url(&self, file_id: &str, expires_in: i32) -> Result<MediaAccessUrl> {
        self.0.access.get_file_url(file_id, expires_in).await
    }

    pub async fn get_file_url_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaAccessUrl> {
        self.0
            .access
            .get_file_url_with_reference(file_id, expires_in, reference)
            .await
    }

    /// Pure read, local first: a cache hit never goes online; a miss returns a short-lived URL,
    /// authorized for the referenced attachment. Never writes the cache ([`Self::cache_remote_media`] does).
    pub async fn resolve_media_access_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaResolvedAccess> {
        self.0
            .access
            .resolve_media_access_with_reference(file_id, expires_in, reference)
            .await
    }

    /// 网关临时直链（`download: true`，适合附件另存为）。
    pub async fn get_temp_url_for_file_download(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaAccessUrl> {
        self.0
            .access
            .get_temp_url_for_file_download(file_id, expires_in)
            .await
    }

    /// 取消进行中的「下载到用户下载目录」任务。
    #[cfg(not(target_arch = "wasm32"))]
    pub fn cancel_user_file_download(&self, download_key: &str) -> bool {
        self.0.cancel_user_file_download(download_key)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn user_download_get_subfolder(&self) -> Result<String> {
        self.0.access.user_download_get_subfolder().await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn user_download_set_subfolder(&self, name: &str) -> Result<()> {
        self.0.user_download_set_subfolder(name).await
    }

    /// SQLite 中已记录的本地绝对路径（文件是否仍存在需上层校验）。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn user_download_get_saved_path(&self, download_key: &str) -> Result<Option<String>> {
        self.0
            .access
            .user_download_get_saved_path(download_key)
            .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn user_download_delete_record(&self, download_key: &str) -> Result<()> {
        self.0.user_download_delete_record(download_key).await
    }

    /// 下载到「系统下载目录 / 子目录」并写入 SQLite；进度经 `on_progress` 回调。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_file_to_user_downloads_folder(
        &self,
        request: UserFileDownloadRequest,
    ) -> Result<String> {
        self.0.download_file_to_user_downloads_folder(request).await
    }

    /// Uses the selected download location and records the result, unless the request supplies a one-time directory.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_to_user_directory(
        &self,
        request: UserFileDownloadRequest,
    ) -> Result<UserFileDownloadResultVo> {
        self.0.download_to_user_directory(request).await
    }

    /// `media.save_plan`: what saving this message's media takes — each picture of an album (or
    /// the one `image_index` names), else its one body — as [`crate::domain::media_save_targets`]
    /// picks them. Pure rules over the stored row, so the browser asks for it too and downloads
    /// itself. Empty when the message carries nothing to save.
    pub async fn save_plan(
        &self,
        request: crate::domain::SaveMessageMediaRequest,
    ) -> Result<crate::domain::MediaSavePlanResponse> {
        self.0.plan.save_plan(request).await
    }

    /// `media.save_message_media`: saves every item of [`Self::save_plan`] to the download
    /// location or a one-time directory. Fails when the message is not on this device or carries nothing to save; a failed
    /// file stops the rest.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn save_message_media(
        &self,
        request: crate::domain::SaveMessageMediaRequest,
    ) -> Result<crate::domain::SaveMessageMediaResponse> {
        self.0.save_message_media(request).await
    }

    /// `media.saved_key`: the download key the timeline checks this message's saved copy by
    /// (`media.user_download_get_saved_path`); none for an album, a voice message or a message
    /// without media.
    pub async fn saved_key(
        &self,
        request: crate::domain::MediaSavedKeyRequest,
    ) -> Result<crate::domain::MediaSavedKeyResponse> {
        self.0.plan.saved_key(request).await
    }

    /// 「下载位置」：实际生效目录、平台默认目录、用户自选目录。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn user_download_get_directory(&self) -> Result<UserDownloadDirectoryVo> {
        self.0.access.user_download_get_directory().await
    }

    /// 设置用户自选的下载目录（绝对路径，须可写）；`None` 回到平台默认目录。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn user_download_set_directory(
        &self,
        directory: Option<&str>,
    ) -> Result<UserDownloadDirectoryVo> {
        self.0.user_download_set_directory(directory).await
    }

    /// 优先返回本地缓存路径，否则返回网关短时 URL。
    pub async fn resolve_media_access(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaResolvedAccess> {
        self.0
            .access
            .resolve_media_access(file_id, expires_in)
            .await
    }

    /// Resolve media for inline chat display without assuming a filesystem.
    pub async fn resolve_for_display(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<RenderableMedia> {
        self.0.access.resolve_for_display(file_id, expires_in).await
    }

    /// Downloads remote media into the local cache (one entry ≤ 32 MiB, one download per file
    /// at a time); a hit returns at once. Give exactly one of `file_id` (a download authorized
    /// for the referenced attachment) or `url`, a stable public address of this deployment's
    /// media origin with no query (cached under that address; takes no reference).
    pub async fn cache_remote_media(
        &self,
        file_id: Option<&str>,
        url: Option<&str>,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaCacheEntryVo> {
        fn given(value: Option<&str>) -> Option<&str> {
            value.map(str::trim).filter(|value| !value.is_empty())
        }
        match (given(file_id), given(url)) {
            (Some(file_id), None) => {
                self.0
                    .cache_remote_media(file_id, expires_in, reference)
                    .await
            }
            (None, Some(url)) if reference.is_none() => self.0.cache_public_url(url).await,
            _ => Err(crate::error::CoreSdkError::localized(
                crate::error::ErrorCode::InvalidParameter,
                "media.cache_remote takes either fileId or url, and a url takes no reference",
            )),
        }
    }

    /// Opens a local observation of a stable public URL accepted by `cache_remote_media`.
    pub async fn watch_cache(&self, url: &str) -> Result<crate::domain::MediaCacheWatchSnapshot> {
        self.1.open(url).await
    }

    /// Reads the newest committed revision of this watch, waiting at most 15 seconds for a commit.
    /// A timeout returns no snapshot; a later call can reuse the same revision.
    pub async fn wait_cache_commit(
        &self,
        subscription_id: &str,
        after_revision: &str,
    ) -> Result<Option<crate::domain::MediaCacheWatchSnapshot>> {
        let revision = after_revision
            .parse::<u64>()
            .ok()
            .filter(|_| after_revision.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::InvalidParameter, "invalid media cache revision")
            })?;
        self.1.wait(subscription_id, revision).await
    }

    /// Releases this account session's watch and wakes its waiting calls.
    pub async fn close_cache_watch(&self, subscription_id: &str) -> Result<bool> {
        self.1.close(subscription_id).await
    }

    pub async fn media_cache_stats(&self) -> Result<MediaCacheStatsVo> {
        self.0.access.media_cache_stats().await
    }

    pub async fn set_media_cache_max_bytes(&self, max_bytes: u64) -> Result<()> {
        self.0.set_media_cache_max_bytes(max_bytes).await
    }

    pub async fn set_media_cache_root(&self, absolute_path: Option<&str>) -> Result<()> {
        self.0.set_media_cache_root(absolute_path).await
    }

    pub async fn clear_media_cache(&self) -> Result<()> {
        self.0.clear_media_cache().await
    }
}

impl MediaApi {
    pub(crate) fn from_snapshot(snapshot: &AccountSnapshot) -> Self {
        Self(snapshot.media.clone(), snapshot.media_watch.clone())
    }
}

impl IMClient {
    pub fn media(&self) -> Result<Arc<MediaApi>> {
        let snapshot = self.runtime.connected_apis_sync()?;
        Ok(Arc::new(MediaApi::from_snapshot(&snapshot)))
    }
}
