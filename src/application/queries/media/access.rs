use std::sync::Arc;

use crate::application::commands::session::SessionOperation;
#[cfg(not(target_arch = "wasm32"))]
use crate::domain::UserDownloadDirectoryVo;
use crate::domain::media::port::MediaServiceAdapter;
use crate::domain::media::port::MessageMediaReference;
use crate::domain::{MediaAccessUrl, MediaCacheStatsVo, MediaResolvedAccess, RenderableMedia};
use crate::error::Result;

#[derive(Clone)]
pub(crate) struct MediaAccess {
    handler: Arc<dyn MediaServiceAdapter>,
    session_guard: SessionOperation,
}

impl MediaAccess {
    pub(crate) fn new(
        handler: Arc<dyn MediaServiceAdapter>,
        session_guard: SessionOperation,
    ) -> Self {
        Self {
            handler,
            session_guard,
        }
    }

    pub(crate) fn with_session(mut self, session_guard: SessionOperation) -> Self {
        self.session_guard = session_guard;
        self
    }

    pub(crate) async fn resolve_attachment(
        &self,
        request: crate::domain::media::ResolveAttachmentRequest,
    ) -> Result<MediaAccessUrl> {
        let media = &request.media;
        // The port and the wire carry seq as int64.
        let seq = i64::try_from(media.message_seq).map_err(|_| {
            crate::CoreSdkError::localized(
                crate::ErrorCode::InvalidParameter,
                "message seq out of range",
            )
        })?;
        let message = MessageMediaReference::new(media.conversation_id.clone(), seq)?;
        self.get_file_url_with_reference(
            &media.file_id,
            request.expires_in.unwrap_or(3600),
            Some(&message),
        )
        .await
    }

    pub(crate) async fn get_file_url(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaAccessUrl> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move { handler.get_file_url(file_id, expires_in).await })
            .await
    }

    pub(crate) async fn get_file_url_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaAccessUrl> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move {
                handler
                    .get_file_url_with_reference(file_id, expires_in, reference)
                    .await
            })
            .await
    }

    pub(crate) async fn resolve_media_access_opts_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        auto_cache: bool,
        reference: Option<&crate::domain::media::port::MessageMediaReference>,
    ) -> Result<MediaResolvedAccess> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move {
                handler
                    .resolve_media_access_opts_with_reference(
                        file_id, expires_in, auto_cache, reference,
                    )
                    .await
            })
            .await
    }

    /// 网关临时直链（`download: true`，适合附件另存为）。
    pub(crate) async fn get_temp_url_for_file_download(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaAccessUrl> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move {
                handler
                    .get_temp_url_for_file_download(file_id, expires_in)
                    .await
            })
            .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn user_download_get_subfolder(&self) -> Result<String> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move { handler.user_download_get_subfolder().await })
            .await
    }

    /// SQLite 中已记录的本地绝对路径（文件是否仍存在需上层校验）。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn user_download_get_saved_path(
        &self,
        download_key: &str,
    ) -> Result<Option<String>> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move { handler.user_download_get_saved_path(download_key).await })
            .await
    }

    /// 「下载位置」：实际生效目录、平台默认目录、用户自选目录。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn user_download_get_directory(&self) -> Result<UserDownloadDirectoryVo> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move { handler.user_download_get_directory().await })
            .await
    }

    /// 同 [`Self::resolve_media_access`]；`auto_cache` 为真时未命中的文件在后台进本地缓存。
    pub(crate) async fn resolve_media_access_opts(
        &self,
        file_id: &str,
        expires_in: i32,
        auto_cache: bool,
    ) -> Result<MediaResolvedAccess> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move {
                handler
                    .resolve_media_access_opts(file_id, expires_in, auto_cache)
                    .await
            })
            .await
    }

    /// 优先返回本地缓存路径，否则返回网关短时 URL。
    pub(crate) async fn resolve_media_access(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaResolvedAccess> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move { handler.resolve_media_access(file_id, expires_in).await })
            .await
    }

    /// Resolve media for inline chat display without assuming a filesystem.
    pub(crate) async fn resolve_for_display(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<RenderableMedia> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move { handler.resolve_for_display(file_id, expires_in).await })
            .await
    }

    pub(crate) async fn media_cache_stats(&self) -> Result<MediaCacheStatsVo> {
        let handler = self.handler.clone();
        self.session_guard
            .run(async move { handler.media_cache_stats().await })
            .await
    }
}
