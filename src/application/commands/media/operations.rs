use std::sync::Arc;

use crate::application::commands::media::copyable_image::{
    CopyableImageRequest, CopyableImageResponse,
};
use crate::application::commands::session::SessionOperation;
use crate::application::queries::{
    MessageViewAssembler,
    media::{access::MediaAccess, save_plan::MediaSavePlan},
};
use crate::domain::link::port::Clock;
use crate::domain::media::port::MediaServiceAdapter;
#[cfg(target_arch = "wasm32")]
use crate::domain::media::port::{CopyImageAccount, CopyImageSession, unsupported_media_operation};
use crate::domain::media::port::{
    MediaMetadata, ProcessedMedia, UploadInput, UploadInputKind, UploadProgressSink,
    UploadTransferPort,
};
use crate::domain::{MediaCacheEntryVo, UploadOptions, UploadProgressCallback, UploadedMedia};
#[cfg(not(target_arch = "wasm32"))]
use crate::domain::{UserDownloadDirectoryVo, UserFileDownloadRequest, UserFileDownloadResultVo};
use crate::error::Result;
use std::{future::Future, path::Path};

#[derive(Clone)]
pub(crate) struct MediaOperations {
    handler: Arc<dyn MediaServiceAdapter>,
    transfers: Arc<dyn UploadTransferPort>,
    transcoder: Option<Arc<dyn crate::domain::media::port::MediaTranscoder>>,
    #[cfg(target_arch = "wasm32")]
    copy_image_account: Option<Arc<dyn CopyImageAccount>>,
    outbox: Option<Arc<dyn crate::domain::ReliableSendQueuePort>>,
    session_guard: SessionOperation,
    pub(crate) access: MediaAccess,
    pub(crate) plan: MediaSavePlan,
}

impl MediaOperations {
    pub(crate) fn new(
        handler: Arc<dyn MediaServiceAdapter>,
        transfers: Arc<dyn UploadTransferPort>,
        session_guard: SessionOperation,
        clock: &'static dyn Clock,
    ) -> Self {
        Self {
            access: MediaAccess::new(handler.clone(), session_guard.clone()),
            plan: MediaSavePlan::new(session_guard.clone(), clock),
            handler,
            transfers,
            transcoder: None,
            #[cfg(target_arch = "wasm32")]
            copy_image_account: None,
            outbox: None,
            session_guard,
        }
    }

    pub(crate) fn with_transcoder(
        mut self,
        transcoder: Option<Arc<dyn crate::domain::media::port::MediaTranscoder>>,
    ) -> Self {
        self.transcoder = transcoder;
        self
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn with_copy_image_account(
        mut self,
        account: Option<Arc<dyn CopyImageAccount>>,
    ) -> Self {
        self.copy_image_account = account;
        self
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn copy_image_session(&self) -> Result<CopyImageSession<'_>> {
        let guard = self.session_guard.generation_guard().ok_or_else(|| {
            crate::CoreSdkError::localized(crate::ErrorCode::NotConnected, "SDK not connected")
        })?;
        let generation = guard
            .captured_generation()
            .ok_or_else(|| guard.session_changed_error())?;
        let account = self
            .copy_image_account
            .as_deref()
            .ok_or_else(|| unsupported_media_operation("flare.media.image_copy_unavailable"))?;
        Ok(CopyImageSession {
            account,
            guard,
            generation,
        })
    }

    pub(crate) async fn copyable_image(
        &self,
        request: CopyableImageRequest,
    ) -> Result<CopyableImageResponse> {
        self.run_session_bound(super::copyable_image::copyable_image(
            self,
            self.transcoder.as_deref(),
            request,
        ))
        .await
    }

    pub(crate) fn clipboard_image_service(&self) -> &dyn MediaServiceAdapter {
        self.handler.as_ref()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn copy_image_source(
        &self,
        file_id: &str,
        reference: &crate::domain::media::port::MessageMediaReference,
        preview: bool,
    ) -> Result<crate::domain::media::port::CopyImageSource<'_>> {
        use crate::domain::media::port::CopyImageSource;

        let access = if preview {
            self.handler
                .resolve_copy_preview(file_id, reference)
                .await?
        } else {
            self.access
                .resolve_media_access_with_reference(file_id, 600, Some(reference))
                .await?
        };
        if let Some(path) = access.local_path {
            return Ok(CopyImageSource::Local(UploadInput::path(path)));
        }
        let remote = access.remote.ok_or_else(|| {
            crate::CoreSdkError::localized(
                crate::ErrorCode::ServiceUnavailable,
                "flare.media.image_copy_download_failed",
            )
        })?;
        self.handler
            .read_copy_image_bytes(&remote)
            .await
            .map(CopyImageSource::Bytes)
    }

    pub(crate) fn with_outbox(
        mut self,
        queue: Option<Arc<dyn crate::domain::ReliableSendQueuePort>>,
    ) -> Self {
        self.outbox = queue;
        self
    }

    pub(crate) fn with_messages(mut self, messages: Arc<MessageViewAssembler>) -> Self {
        self.plan = self.plan.with_messages(messages);
        self
    }

    pub(crate) fn with_session(mut self, session: SessionOperation) -> Self {
        self.access = self.access.with_session(session.clone());
        self.plan = self.plan.with_session(session.clone());
        self.session_guard = session;
        self
    }

    pub(crate) async fn cancel_upload(&self, transfer_id: &str) -> Result<bool> {
        self.session_guard.ensure_active().await?;
        if self.transfers.cancel(transfer_id) {
            return Ok(true);
        }
        match &self.outbox {
            Some(queue) => queue.cancel_upload(transfer_id).await,
            None => Ok(false),
        }
    }

    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let progress: Option<UploadProgressSink> = self
            .session_guard
            .guard_callback(on_progress)
            .map(|callback| Box::new(move |progress| callback(progress)) as _);
        self.session_guard
            .run(self.transfers.upload(media, options, progress))
            .await
    }

    async fn ensure_session_active(&self) -> Result<()> {
        self.session_guard.ensure_active().await
    }

    pub(crate) async fn upload_recovery(
        &self,
        source_kind: &str,
    ) -> Result<crate::domain::media::MediaUploadRecovery> {
        self.session_guard.ensure_active().await?;
        let source = match source_kind {
            "path" => UploadInputKind::Path,
            "blob" => UploadInputKind::Blob,
            "bytes" => UploadInputKind::Bytes,
            "uri" => UploadInputKind::Uri,
            "asset" => UploadInputKind::Asset,
            other => UploadInputKind::Custom(other.into()),
        };
        Ok(self.handler.upload_recovery(&source))
    }

    /// One cancel for any transfer: an upload's `UploadOptions.transfer_id`, or a saved
    /// download's `download_key`. A cancelled download removes its temporary file and
    /// never publishes a partial file. Returns whether a running transfer was found.
    pub(crate) async fn cancel_transfer(&self, transfer_id: &str) -> Result<bool> {
        if self.cancel_upload(transfer_id).await? {
            return Ok(true);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let download = self.cancel_user_file_download(transfer_id);
        #[cfg(target_arch = "wasm32")]
        let download = false; // browsers save through the host, not a core transfer
        Ok(download)
    }

    pub(crate) async fn upload_file_from_path(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
    ) -> Result<UploadedMedia> {
        self.ensure_session_active().await?;
        self.upload_file_from_path_with_progress(path, options, None)
            .await
    }

    pub(crate) async fn upload_file_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.ensure_session_active().await?;
        let source = UploadInput::path(path.as_ref().to_string_lossy().to_string());
        self.upload_source_with_progress(source, options, on_progress)
            .await
    }

    pub(crate) async fn upload_source(
        &self,
        source: UploadInput,
        options: Option<UploadOptions>,
    ) -> Result<UploadedMedia> {
        self.ensure_session_active().await?;
        self.upload_source_with_progress(source, options, None)
            .await
    }

    pub(crate) async fn upload_source_with_progress(
        &self,
        source: UploadInput,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let metadata = source.metadata.clone().unwrap_or_default();
        let media = ProcessedMedia {
            source,
            metadata,
            payload: None,
        };
        self.upload(media, options, on_progress).await
    }

    pub(crate) async fn upload_bytes(
        &self,
        bytes: Vec<u8>,
        file_name: impl Into<String>,
        mime_type: impl Into<String>,
        options: Option<UploadOptions>,
    ) -> Result<UploadedMedia> {
        self.ensure_session_active().await?;
        self.upload_bytes_with_progress(bytes, file_name, mime_type, options, None)
            .await
    }

    pub(crate) async fn upload_bytes_with_progress(
        &self,
        bytes: Vec<u8>,
        file_name: impl Into<String>,
        mime_type: impl Into<String>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let metadata = MediaMetadata {
            file_name: file_name.into(),
            mime_type: mime_type.into(),
            size: bytes.len() as u64,
            ..Default::default()
        };
        let source = UploadInput {
            kind: UploadInputKind::Bytes,
            locator: "memory".to_string(),
            metadata: Some(metadata.clone()),
        };
        let media = ProcessedMedia {
            source,
            metadata,
            payload: Some(bytes),
        };
        self.upload(media, options, on_progress).await
    }

    pub(crate) async fn upload_image_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.ensure_session_active().await?;
        self.upload_file_from_path_with_progress(path, options, on_progress)
            .await
    }

    pub(crate) async fn upload_video_from_path_with_progress(
        &self,
        path: impl AsRef<Path>,
        options: Option<UploadOptions>,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        self.ensure_session_active().await?;
        self.upload_file_from_path_with_progress(path, options, on_progress)
            .await
    }

    pub(crate) async fn delete_file(&self, file_id: &str, hard_delete: bool) -> Result<bool> {
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.delete_file(file_id, hard_delete).await })
            .await
    }

    /// 取消进行中的「下载到用户下载目录」任务。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cancel_user_file_download(&self, download_key: &str) -> bool {
        !self.session_guard.retired() && self.handler.cancel_user_file_download(download_key)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn user_download_set_subfolder(&self, name: &str) -> Result<()> {
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.user_download_set_subfolder(name).await })
            .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn user_download_delete_record(&self, download_key: &str) -> Result<()> {
        let handler = self.handler.clone();
        self.run_session_bound(
            async move { handler.user_download_delete_record(download_key).await },
        )
        .await
    }

    /// 下载到「系统下载目录 / 子目录」并写入 SQLite；进度经 `on_progress` 回调。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn download_file_to_user_downloads_folder(
        &self,
        mut request: UserFileDownloadRequest,
    ) -> Result<String> {
        request.on_progress = self.session_guard.guard_callback(request.on_progress);
        let handler = self.handler.clone();
        self.run_session_bound(async move {
            handler
                .download_file_to_user_downloads_folder(request)
                .await
        })
        .await
    }

    /// 保存到「下载位置」（用户自选目录或平台默认目录）并写入 SQLite；返回保存结果。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn download_to_user_directory(
        &self,
        mut request: UserFileDownloadRequest,
    ) -> Result<UserFileDownloadResultVo> {
        request.on_progress = self.session_guard.guard_callback(request.on_progress);
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.download_to_user_directory(request).await })
            .await
    }

    /// `media.save_message_media`: saves every item of [`MediaSavePlan::save_plan`] to the download
    /// location. Fails when the message is not on this device or carries nothing to save; a failed
    /// file stops the rest.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn save_message_media(
        &self,
        request: crate::domain::SaveMessageMediaRequest,
    ) -> Result<crate::domain::SaveMessageMediaResponse> {
        let message = self.plan.local_message(&request.message_id).await?;
        let plan = self.plan.for_message(&message, request.image_index)?;
        if plan.items.is_empty() {
            return Err(crate::error::CoreSdkError::localized(
                crate::error::ErrorCode::InvalidParameter,
                "sdk.media.save.nothing_to_save",
            ));
        }
        let requests = plan
            .items
            .into_iter()
            .map(|item| UserFileDownloadRequest {
                download_key: item.download_key,
                display_file_name: item.file_name,
                source_path: None,
                source_http_url: item.url,
                remote_file_id: item.file_id,
                message_conversation_id: Some(message.conversation_id.clone()),
                message_seq: i64::try_from(message.conversation_seq).ok(),
                expires_in: 3600,
                on_progress: None,
                target_directory: None,
                require_image: item.kind == crate::domain::MediaSaveKind::Image,
            })
            .collect();
        let saved = self
            .run_session_bound(
                self.handler
                    .download_message_media(requests, request.target_directory),
            )
            .await?
            .into_iter()
            .map(|result| crate::domain::SavedMediaFile {
                path: result.path,
                directory: result.directory,
                file_name: result.file_name,
                size_bytes: result.size_bytes,
                from_cache: result.from_cache,
                download_key: result.download_key,
            })
            .collect();
        Ok(crate::domain::SaveMessageMediaResponse { saved })
    }

    /// 设置用户自选的下载目录（绝对路径，须可写）；`None` 回到平台默认目录。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn user_download_set_directory(
        &self,
        directory: Option<&str>,
    ) -> Result<UserDownloadDirectoryVo> {
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.user_download_set_directory(directory).await })
            .await
    }

    /// 下载远程媒体并写入本地缓存与 SQLite 对照表；带消息引用时先授权该可见附件。
    pub(crate) async fn cache_remote_media(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaCacheEntryVo> {
        let handler = self.handler.clone();
        self.run_session_bound(async move {
            handler
                .cache_remote_media(file_id, expires_in, reference)
                .await
        })
        .await
    }

    /// Writes the file at a stable public address of this deployment into the local cache.
    pub(crate) async fn cache_public_url(&self, url: &str) -> Result<MediaCacheEntryVo> {
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.cache_public_url(url).await })
            .await
    }

    pub(crate) async fn set_media_cache_max_bytes(&self, max_bytes: u64) -> Result<()> {
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.set_media_cache_max_bytes(max_bytes).await })
            .await
    }

    pub(crate) async fn set_media_cache_root(&self, absolute_path: Option<&str>) -> Result<()> {
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.set_media_cache_root(absolute_path).await })
            .await
    }

    pub(crate) async fn clear_media_cache(&self) -> Result<()> {
        let handler = self.handler.clone();
        self.run_session_bound(async move { handler.clear_media_cache().await })
            .await
    }

    async fn run_session_bound<T>(&self, operation: impl Future<Output = Result<T>>) -> Result<T> {
        self.session_guard.run(operation).await
    }
}
