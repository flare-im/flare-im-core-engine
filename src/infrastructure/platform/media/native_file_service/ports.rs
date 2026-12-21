use super::super::clipboard_variant;
use super::*;
use crate::domain::media::port::{ClipboardImageTicket, MessageMediaReference};

#[async_trait]
impl MediaProcessor for MediaService {
    async fn inspect(&self, source: &UploadInput) -> Result<MediaMetadata> {
        if let Some(metadata) = &source.metadata {
            return Ok(metadata.clone());
        }

        let local_path = local_path_from_media_source(source)?;
        let path = Path::new(&local_path);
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

        Ok(MediaMetadata {
            mime_type: infer_mime_type(&file_name),
            file_name,
            size: metadata.len(),
            width: None,
            height: None,
            duration_ms: None,
            extra: HashMap::new(),
        })
    }

    async fn prepare_upload(
        &self,
        source: UploadInput,
        _options: Option<UploadOptions>,
    ) -> Result<ProcessedMedia> {
        let metadata = self.inspect(&source).await?;
        Ok(ProcessedMedia {
            source,
            metadata,
            payload: None,
        })
    }
}

#[async_trait]
impl MediaUploader for MediaService {
    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        if let Some(bytes) = media.payload {
            let progress = progress.map(|sink| Arc::new(sink) as UploadProgressCallback);
            return self
                .upload_bytes_with_progress(
                    bytes,
                    media.metadata.file_name,
                    media.metadata.mime_type,
                    options,
                    progress,
                )
                .await;
        }
        let local_path = local_path_from_media_source(&media.source)?;
        let progress = progress.map(|sink| Arc::new(sink) as UploadProgressCallback);
        self.upload_file_from_path_with_progress(Path::new(&local_path), options, progress)
            .await
    }
}

#[async_trait]
impl MediaServiceAdapter for MediaService {
    async fn resolve_copy_preview(
        &self,
        file_id: &str,
        reference: &MessageMediaReference,
    ) -> Result<MediaResolvedAccess> {
        Ok(MediaResolvedAccess {
            source: "remote".into(),
            local_path: None,
            remote: Some(
                self.get_file_url_with_reference(file_id, 60, Some(reference))
                    .await?,
            ),
        })
    }

    async fn resolve_clipboard_image(
        &self,
        file_id: &str,
        reference: &MessageMediaReference,
    ) -> Result<Option<ClipboardImageTicket>> {
        clipboard_variant::resolve(&self.http, file_id, reference).await
    }

    async fn prepare_clipboard_image(
        &self,
        file_id: &str,
        reference: &MessageMediaReference,
    ) -> Result<()> {
        clipboard_variant::prepare(&self.http, file_id, reference).await
    }

    async fn read_clipboard_image(&self, ticket: &ClipboardImageTicket) -> Result<Vec<u8>> {
        clipboard_variant::read(&self.http, ticket).await
    }

    fn upload_recovery(
        &self,
        source: &crate::domain::media::port::UploadInputKind,
    ) -> crate::domain::media::MediaUploadRecovery {
        let resume = matches!(source, crate::domain::media::port::UploadInputKind::Path)
            && self.upload_manifest_store.is_some();
        crate::domain::media::MediaUploadRecovery {
            same_session: resume,
            after_restart: resume,
            requires_source_reselection: false,
        }
    }
    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        <Self as MediaUploader>::upload(self, media, options, progress).await
    }

    async fn delete_file(&self, file_id: &str, hard_delete: bool) -> Result<bool> {
        MediaService::delete_file(self, file_id, hard_delete).await
    }

    async fn get_file_url(&self, file_id: &str, expires_in: i32) -> Result<MediaAccessUrl> {
        MediaService::get_file_url(self, file_id, expires_in).await
    }

    async fn get_file_url_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaAccessUrl> {
        self.get_access_url(
            file_id,
            expires_in,
            false,
            reference.map(|r| r.conversation_id()),
            reference.map(|r| r.message_seq()),
        )
        .await
    }

    async fn get_temp_url_for_file_download(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaAccessUrl> {
        MediaService::get_temp_url_for_file_download(self, file_id, expires_in).await
    }

    async fn resolve_media_access(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaResolvedAccess> {
        MediaService::resolve_media_access(self, file_id, expires_in, None).await
    }

    async fn cache_remote_media(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaCacheEntryVo> {
        MediaService::cache_remote_media(self, file_id, expires_in, reference).await
    }

    async fn cache_public_url(&self, url: &str) -> Result<MediaCacheEntryVo> {
        MediaService::cache_public_url(self, url).await
    }

    async fn media_cache_stats(&self) -> Result<crate::domain::MediaCacheStatsVo> {
        MediaService::media_cache_stats(self).await
    }

    async fn set_media_cache_max_bytes(&self, max_bytes: u64) -> Result<()> {
        MediaService::set_media_cache_max_bytes(self, max_bytes).await
    }

    async fn set_media_cache_root(&self, absolute_path: Option<&str>) -> Result<()> {
        MediaService::set_media_cache_root(self, absolute_path).await
    }

    async fn clear_media_cache(&self) -> Result<()> {
        MediaService::clear_media_cache(self).await
    }

    fn cancel_user_file_download(&self, download_key: &str) -> bool {
        MediaService::cancel_user_file_download(self, download_key)
    }

    async fn user_download_get_subfolder(&self) -> Result<String> {
        MediaService::user_download_get_subfolder(self).await
    }

    async fn user_download_set_subfolder(&self, name: &str) -> Result<()> {
        MediaService::user_download_set_subfolder(self, name).await
    }

    async fn user_download_get_saved_path(&self, download_key: &str) -> Result<Option<String>> {
        MediaService::user_download_get_saved_path(self, download_key).await
    }

    async fn user_download_delete_record(&self, download_key: &str) -> Result<()> {
        MediaService::user_download_delete_record(self, download_key).await
    }

    async fn download_file_to_user_downloads_folder(
        &self,
        request: UserFileDownloadRequest,
    ) -> Result<String> {
        MediaService::download_file_to_user_downloads_folder(self, request).await
    }

    async fn download_to_user_directory(
        &self,
        request: UserFileDownloadRequest,
    ) -> Result<UserFileDownloadResultVo> {
        MediaService::download_to_user_directory(self, request).await
    }

    async fn download_message_media(
        &self,
        requests: Vec<UserFileDownloadRequest>,
        target_directory: Option<String>,
    ) -> Result<Vec<UserFileDownloadResultVo>> {
        MediaService::download_message_media(self, requests, target_directory).await
    }

    async fn user_download_get_directory(&self) -> Result<UserDownloadDirectoryVo> {
        MediaService::user_download_get_directory(self).await
    }

    async fn user_download_set_directory(
        &self,
        directory: Option<&str>,
    ) -> Result<UserDownloadDirectoryVo> {
        MediaService::user_download_set_directory(self, directory).await
    }

    async fn resolve_media_access_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaResolvedAccess> {
        MediaService::resolve_media_access(self, file_id, expires_in, reference).await
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn read_copy_image_bytes(&self, access: &MediaAccessUrl) -> Result<Vec<u8>> {
        let max_bytes = usize::try_from(crate::domain::media::ImageVariantPolicy::MAX_SOURCE_BYTES)
            .map_err(|_| {
                CoreSdkError::system("image copy limit exceeds the platform byte range")
            })?;
        let (bytes, _) = self
            .http
            .get_private_bytes_full_url(&access.url, &HashMap::new(), max_bytes)
            .await?;
        Ok(bytes)
    }
}
