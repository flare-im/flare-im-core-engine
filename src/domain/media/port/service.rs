//! Media ports.
//!
//! Media is platform-specific at the edges: browsers provide File/Blob,
//! mobile platforms provide URI or asset identifiers, and desktop/native
//! platforms often provide filesystem paths. The core only depends on this
//! normalized contract.

use async_trait::async_trait;
use std::{collections::HashMap, sync::Arc};

use crate::domain::{
    MediaAccessUrl, MediaCacheEntryVo, MediaDestinationDescriptor, MediaDestinationKind,
    MediaResolvedAccess, RenderableMedia, UploadOptions, UploadedMedia,
};
use crate::domain::{MediaCacheStatsVo, UserDownloadDirectoryVo, UserFileDownloadResultVo};
use crate::domain::{UploadProgress, UserFileDownloadRequest};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// A stored message attachment read; authorization remains with the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageMediaReference {
    conversation_id: String,
    message_seq: i64,
}

impl MessageMediaReference {
    pub fn new(conversation_id: String, message_seq: i64) -> Result<Self> {
        if conversation_id.trim().is_empty()
            || conversation_id != conversation_id.trim()
            || conversation_id.len() > 128
            || message_seq <= 0
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "invalid message media reference",
            ));
        }
        Ok(Self {
            conversation_id,
            message_seq,
        })
    }
    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }
    pub fn message_seq(&self) -> i64 {
        self.message_seq
    }
}

#[derive(Debug, Clone, Default)]
pub struct MediaMetadata {
    pub file_name: String,
    pub mime_type: String,
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
    pub extra: HashMap<String, String>,
}

/// How the uploader reads an [`UploadInput`].
#[derive(Debug, Clone)]
pub enum UploadInputKind {
    Path,
    Uri,
    Blob,
    Bytes,
    Asset,
    Custom(String),
}

/// A local file, URI or in-memory payload handed to the media uploader.
///
/// A message's media enters as a [`crate::domain::media::MediaSource`]; its local variants become an
/// `UploadInput` when `send` uploads them.
#[derive(Debug, Clone)]
pub struct UploadInput {
    pub kind: UploadInputKind,
    pub locator: String,
    pub metadata: Option<MediaMetadata>,
}

impl UploadInput {
    pub fn path(locator: impl Into<String>) -> Self {
        Self {
            kind: UploadInputKind::Path,
            locator: locator.into(),
            metadata: None,
        }
    }

    pub fn uri(locator: impl Into<String>) -> Self {
        Self {
            kind: UploadInputKind::Uri,
            locator: locator.into(),
            metadata: None,
        }
    }

    pub fn blob(locator: impl Into<String>) -> Self {
        Self {
            kind: UploadInputKind::Blob,
            locator: locator.into(),
            metadata: None,
        }
    }

    pub fn bytes(locator: impl Into<String>, metadata: MediaMetadata) -> Self {
        Self {
            kind: UploadInputKind::Bytes,
            locator: locator.into(),
            metadata: Some(metadata),
        }
    }

    pub fn asset(locator: impl Into<String>) -> Self {
        Self {
            kind: UploadInputKind::Asset,
            locator: locator.into(),
            metadata: None,
        }
    }

    pub fn custom(kind: impl Into<String>, locator: impl Into<String>) -> Self {
        Self {
            kind: UploadInputKind::Custom(kind.into()),
            locator: locator.into(),
            metadata: None,
        }
    }

    pub fn with_metadata(mut self, metadata: MediaMetadata) -> Self {
        self.metadata = Some(metadata);
        self
    }
}

#[derive(Debug, Clone)]
pub struct ProcessedMedia {
    pub source: UploadInput,
    pub metadata: MediaMetadata,
    pub payload: Option<Vec<u8>>,
}

#[derive(Clone, Default)]
pub struct MediaHost {
    pub reader: Option<Arc<dyn MediaSourceReader>>,
    pub sink: Option<Arc<dyn MediaSink>>,
    pub http: Option<Arc<dyn MediaHttp>>,
    pub transcoder: Option<Arc<dyn MediaTranscoder>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaSinkCapabilities {
    pub inline_display: bool,
    pub save_to_device: bool,
    pub path: bool,
    pub bytes: bool,
}

impl MediaSinkCapabilities {
    pub fn save_to_device() -> Self {
        Self {
            inline_display: false,
            save_to_device: true,
            path: false,
            bytes: false,
        }
    }

    pub fn supports(&self, destination: &MediaDestinationDescriptor) -> bool {
        match destination.kind {
            MediaDestinationKind::InlineDisplay => self.inline_display,
            MediaDestinationKind::SaveToDevice => self.save_to_device,
            MediaDestinationKind::Path => self.path,
            MediaDestinationKind::Bytes => self.bytes,
        }
    }
}

pub struct MediaByteStream {
    pub chunks: Vec<Vec<u8>>,
}

pub struct MediaDeliverMeta {
    pub file_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub destination: MediaDestinationDescriptor,
}

#[derive(Debug, Clone)]
pub struct MediaDeliveryResult {
    pub destination: MediaDestinationDescriptor,
    pub render_url: Option<String>,
    pub saved_path: Option<String>,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct MediaHttpRequest {
    pub method: String,
    pub url: String,
    pub headers: HashMap<String, String>,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct MediaHttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

/// A JPEG a send uploads next to, or in place of, the picture it was given.
#[derive(Debug, Clone)]
pub struct EncodedImage {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// What one picture goes out as, sized by [`crate::domain::media::ImageVariantPolicy`].
#[derive(Debug, Clone)]
pub struct ImageVariants {
    /// Display size of the picture receivers get as `source`, turned upright.
    pub width: u32,
    pub height: u32,
    pub blurhash: String,
    /// A separate thumbnail when requested by the variant mode and encoding succeeds.
    pub thumbnail: Option<EncodedImage>,
    /// The compressed picture; `None` uploads the given file unchanged.
    pub original: Option<EncodedImage>,
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait MediaSourceReader: Send + Sync {
    async fn inspect(&self, source: &UploadInput) -> Result<MediaMetadata>;
    async fn read_part(&self, source: &UploadInput, offset: u64, len: u64) -> Result<Vec<u8>>;
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait MediaSink: Send + Sync {
    async fn deliver(
        &self,
        stream: MediaByteStream,
        meta: MediaDeliverMeta,
    ) -> Result<MediaDeliveryResult>;

    fn capabilities(&self) -> MediaSinkCapabilities;
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait MediaHttp: Send + Sync {
    async fn send(&self, request: MediaHttpRequest) -> Result<MediaHttpResponse>;
}

/// Short-lived private read for the fixed clipboard PNG recipe.
pub struct ClipboardImageTicket {
    pub url: String,
    pub expires_at_ms: u64,
    pub byte_size: usize,
    pub width: u32,
    pub height: u32,
}

pub enum CopyImageSource<'a> {
    Local(UploadInput),
    #[cfg(not(target_arch = "wasm32"))]
    Bytes(Vec<u8>),
    Remote {
        file_id: &'a str,
        reference: &'a MessageMediaReference,
        #[cfg(target_arch = "wasm32")]
        session: CopyImageSession<'a>,
    },
}

/// Account partition of the store opened for a browser session.
#[cfg(target_arch = "wasm32")]
pub trait CopyImageAccount: Send + Sync {
    fn active_partition(&self) -> Result<&str>;
}

/// Borrowed from the account facade for one invocation of the browser transcoder.
#[cfg(target_arch = "wasm32")]
pub struct CopyImageSession<'a> {
    pub(crate) account: &'a dyn CopyImageAccount,
    pub(crate) guard: &'a dyn crate::domain::session::port::SessionGeneration,
    pub(crate) generation: u64,
}

#[cfg(target_arch = "wasm32")]
impl CopyImageSession<'_> {
    pub fn active_scope(&self) -> Result<(&str, u64)> {
        if !self.guard.is_current() {
            return Err(self.guard.session_changed_error());
        }
        Ok((self.account.active_partition()?, self.generation))
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait MediaTranscoder: Send + Sync {
    /// Encode a single still PNG. `None` for the edge selects the original's copy pixel limit.
    /// `Ok(None)` means a confirmed oversize original or an undersize preview.
    /// Passing an edge requires the preview to reach that edge before resizing.
    async fn image_to_png(
        &self,
        _source: CopyImageSource<'_>,
        _max_edge: Option<u32>,
    ) -> Result<Option<EncodedImage>> {
        Err(unsupported_media_operation(
            "flare.media.image_copy_unavailable",
        ))
    }

    /// The variants of a picture to send. `send_original` keeps the file as given.
    /// `None` when this platform does not decode the picture.
    async fn image_variants(
        &self,
        source: &UploadInput,
        send_original: bool,
    ) -> Result<Option<ImageVariants>>;

    /// The variants of one image in a group. A host may make a separate thumbnail even
    /// when the static picture already fits the thumbnail dimensions.
    async fn image_group_item_variants(
        &self,
        source: &UploadInput,
        send_original: bool,
    ) -> Result<Option<ImageVariants>> {
        self.image_variants(source, send_original).await
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait MediaProcessor: Send + Sync {
    async fn inspect(&self, source: &UploadInput) -> Result<MediaMetadata>;

    async fn prepare_upload(
        &self,
        source: UploadInput,
        options: Option<UploadOptions>,
    ) -> Result<ProcessedMedia>;
}

pub type UploadProgressSink = Box<dyn Fn(UploadProgress) + Send + Sync>;

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait MediaUploader: Send + Sync {
    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia>;
}

/// Runs and cancels uploads admitted by the account's transfer registry.
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub(crate) trait UploadTransferPort: Send + Sync {
    fn cancel(&self, id: &str) -> bool;

    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia>;
}

/// High-level media service port consumed by client facades and message
/// use-cases.
///
/// Platform adapters may implement only upload and return the default
/// unsupported errors for cache/download management, but the core never needs
/// to know whether the implementation is native files, Web Blob, RN URI,
/// uni-app temp file, Android content URI, iOS asset, or Flutter plugin IO.
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait MediaServiceAdapter: Send + Sync {
    fn upload_recovery(
        &self,
        _source: &UploadInputKind,
    ) -> crate::domain::media::MediaUploadRecovery {
        Default::default()
    }

    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia>;

    async fn delete_file(&self, _file_id: &str, _hard_delete: bool) -> Result<bool> {
        Err(unsupported_media_operation("delete_file"))
    }

    async fn get_file_url(&self, _file_id: &str, _expires_in: i32) -> Result<MediaAccessUrl> {
        Err(unsupported_media_operation("get_file_url"))
    }

    async fn get_file_url_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&MessageMediaReference>,
    ) -> Result<MediaAccessUrl> {
        if reference.is_some() {
            return Err(unsupported_media_operation("message media read"));
        }
        self.get_file_url(file_id, expires_in).await
    }

    async fn get_temp_url_for_file_download(
        &self,
        _file_id: &str,
        _expires_in: i32,
    ) -> Result<MediaAccessUrl> {
        Err(unsupported_media_operation(
            "get_temp_url_for_file_download",
        ))
    }

    async fn resolve_media_access(
        &self,
        _file_id: &str,
        _expires_in: i32,
    ) -> Result<MediaResolvedAccess> {
        Err(unsupported_media_operation("resolve_media_access"))
    }

    /// Pure read, local first: a cached copy is returned without going online; on a miss the
    /// gateway signs a URL, authorizing the referenced attachment. Never writes the cache (use
    /// [`Self::cache_remote_media`]).
    async fn resolve_media_access_with_reference(
        &self,
        file_id: &str,
        expires_in: i32,
        reference: Option<&MessageMediaReference>,
    ) -> Result<MediaResolvedAccess> {
        if reference.is_none() {
            return self.resolve_media_access(file_id, expires_in).await;
        }
        Ok(MediaResolvedAccess {
            source: "remote".into(),
            local_path: None,
            remote: Some(
                self.get_file_url_with_reference(file_id, expires_in, reference)
                    .await?,
            ),
        })
    }

    /// Read the signed body for one copy invocation without filling the display cache.
    #[cfg(not(target_arch = "wasm32"))]
    async fn read_copy_image_bytes(&self, _access: &MediaAccessUrl) -> Result<Vec<u8>> {
        Err(unsupported_media_operation(
            "flare.media.image_copy_unavailable",
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn resolve_copy_preview(
        &self,
        file_id: &str,
        reference: &MessageMediaReference,
    ) -> Result<MediaResolvedAccess> {
        self.resolve_media_access_with_reference(file_id, 60, Some(reference))
            .await
    }

    async fn resolve_clipboard_image(
        &self,
        _file_id: &str,
        _reference: &MessageMediaReference,
    ) -> Result<Option<ClipboardImageTicket>> {
        Err(unsupported_media_operation(
            "flare.media.image_copy_variant_unavailable",
        ))
    }

    async fn prepare_clipboard_image(
        &self,
        _file_id: &str,
        _reference: &MessageMediaReference,
    ) -> Result<()> {
        Err(unsupported_media_operation(
            "flare.media.image_copy_variant_unavailable",
        ))
    }

    async fn read_clipboard_image(&self, _ticket: &ClipboardImageTicket) -> Result<Vec<u8>> {
        Err(unsupported_media_operation(
            "flare.media.image_copy_variant_unavailable",
        ))
    }

    async fn resolve_for_display(&self, file_id: &str, expires_in: i32) -> Result<RenderableMedia> {
        let resolved = self.resolve_media_access(file_id, expires_in).await?;
        Ok(RenderableMedia::from_resolved_access(file_id, resolved))
    }

    /// Writes `file_id` into the local cache; a hit returns without going online, a download
    /// is authorized for the referenced attachment.
    async fn cache_remote_media(
        &self,
        _file_id: &str,
        _expires_in: i32,
        _reference: Option<&MessageMediaReference>,
    ) -> Result<MediaCacheEntryVo> {
        Err(unsupported_media_operation("cache_remote_media"))
    }

    /// Writes the file at a stable public address of this deployment into the local cache,
    /// keyed by the address; a hit returns without going online.
    async fn cache_public_url(&self, _url: &str) -> Result<MediaCacheEntryVo> {
        Err(unsupported_media_operation("cache_public_url"))
    }

    async fn media_cache_stats(&self) -> Result<MediaCacheStatsVo> {
        Err(unsupported_media_operation("media_cache_stats"))
    }

    async fn set_media_cache_max_bytes(&self, _max_bytes: u64) -> Result<()> {
        Err(unsupported_media_operation("set_media_cache_max_bytes"))
    }

    async fn set_media_cache_root(&self, _absolute_path: Option<&str>) -> Result<()> {
        Err(unsupported_media_operation("set_media_cache_root"))
    }

    async fn clear_media_cache(&self) -> Result<()> {
        Err(unsupported_media_operation("clear_media_cache"))
    }

    fn cancel_user_file_download(&self, _download_key: &str) -> bool {
        false
    }

    async fn user_download_get_subfolder(&self) -> Result<String> {
        Err(unsupported_media_operation("user_download_get_subfolder"))
    }

    async fn user_download_set_subfolder(&self, _name: &str) -> Result<()> {
        Err(unsupported_media_operation("user_download_set_subfolder"))
    }

    async fn user_download_get_saved_path(&self, _download_key: &str) -> Result<Option<String>> {
        Err(unsupported_media_operation("user_download_get_saved_path"))
    }

    async fn user_download_delete_record(&self, _download_key: &str) -> Result<()> {
        Err(unsupported_media_operation("user_download_delete_record"))
    }

    async fn download_file_to_user_downloads_folder(
        &self,
        _request: UserFileDownloadRequest,
    ) -> Result<String> {
        Err(unsupported_media_operation(
            "download_file_to_user_downloads_folder",
        ))
    }

    async fn download_to_user_directory(
        &self,
        _request: UserFileDownloadRequest,
    ) -> Result<UserFileDownloadResultVo> {
        Err(unsupported_media_operation("download_to_user_directory"))
    }

    /// Saves the message's files in order using one destination resolved for the whole operation.
    async fn download_message_media(
        &self,
        _requests: Vec<UserFileDownloadRequest>,
        _target_directory: Option<String>,
    ) -> Result<Vec<UserFileDownloadResultVo>> {
        Err(unsupported_media_operation("download_message_media"))
    }

    async fn user_download_get_directory(&self) -> Result<UserDownloadDirectoryVo> {
        Err(unsupported_media_operation("user_download_get_directory"))
    }

    async fn user_download_set_directory(
        &self,
        _directory: Option<&str>,
    ) -> Result<UserDownloadDirectoryVo> {
        Err(unsupported_media_operation("user_download_set_directory"))
    }
}

pub fn unsupported_media_operation(operation: &str) -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::OperationNotSupported,
        format!("{operation} is not supported by the configured media adapter"),
    )
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/media/port/service/tests.rs"]
mod tests;
