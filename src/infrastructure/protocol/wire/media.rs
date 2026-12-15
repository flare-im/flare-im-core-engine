//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::media::model::access::{
    MediaAccessUrl, MediaDestinationDescriptor, MediaDestinationKind, MediaRef,
    MediaResolvedAccess, MediaUploadRecovery, RenderableMedia, RenderableMediaKind,
    ResolveAttachmentRequest, UploadOptions, UploadPurpose, UploadedMedia,
};
use crate::domain::media::model::cache::{
    MediaCacheEntryVo, MediaCacheStatsVo, UserDownloadDirectoryVo, UserFileDownloadResultVo,
};
use crate::domain::media::model::download_manifest::DownloadManifestState;
use crate::domain::media::model::progress::FileDownloadProgress;
use crate::domain::media::model::progressive::MediaProgressiveStage;
use crate::domain::media::model::source::MediaSource;
use crate::domain::media::model::upload_manifest::{
    DirectUploadTransportKindVo, UploadManifestState, UploadSourceKind,
};

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MediaAccessUrl", rename_all = "camelCase")]
#[schemars(rename = "MediaAccessUrl")]
struct MediaAccessUrlWire {
    pub url: String,
    pub cdn_url: Option<String>,
}

/// 媒体访问结果。优先返回本地缓存路径，缓存未命中时返回短时远程地址。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MediaResolvedAccess", rename_all = "camelCase")]
#[schemars(rename = "MediaResolvedAccess")]
struct MediaResolvedAccessWire {
    /// `"local"` 或 `"remote"`
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<MediaAccessUrl>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MediaDestinationKind", rename_all = "camelCase")]
#[schemars(rename = "MediaDestinationKind")]
enum MediaDestinationKindWire {
    InlineDisplay,
    SaveToDevice,
    Path,
    Bytes,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MediaDestinationDescriptor", rename_all = "camelCase")]
#[schemars(rename = "MediaDestinationDescriptor")]
struct MediaDestinationDescriptorWire {
    pub kind: MediaDestinationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "RenderableMediaKind", rename_all = "camelCase")]
#[schemars(rename = "RenderableMediaKind")]
enum RenderableMediaKindWire {
    LocalPath,
    RemoteUrl,
    ObjectUrl,
    Bytes,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "RenderableMedia", rename_all = "camelCase")]
#[schemars(rename = "RenderableMedia")]
struct RenderableMediaWire {
    pub file_id: String,
    pub destination: MediaDestinationDescriptor,
    pub kind: RenderableMediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<MediaAccessUrl>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "UploadedMedia", rename_all = "camelCase")]
#[schemars(rename = "UploadedMedia")]
struct UploadedMediaWire {
    pub file_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub size: i64,
    pub url: Option<String>,
    pub cdn_url: Option<String>,
}

/// Resume guarantees for an upload when the caller supplies the same source again.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MediaUploadRecovery", rename_all = "camelCase")]
#[schemars(rename = "MediaUploadRecovery")]
struct MediaUploadRecoveryWire {
    /// Retrying with the same `transfer_id` in this process sends only missing parts.
    pub same_session: bool,
    /// The upload survives an app restart without the caller supplying the source again.
    pub after_restart: bool,
    /// After a restart the user must pick or re-authorize the file before resuming
    /// (browser File handles and revoked document permissions).
    pub requires_source_reselection: bool,
}

/// A stored attachment can be resolved with just its file ID and message coordinates.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MediaRef", rename_all = "camelCase")]
#[schemars(rename = "MediaRef")]
struct MediaRefWire {
    pub file_id: String,
    pub conversation_id: String,
    /// The message's `conversation_seq`.
    pub message_seq: u64,
}

/// Resolve an attachment to a short-lived access URL. `expires_in` defaults to one hour.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ResolveAttachmentRequest", rename_all = "camelCase")]
#[schemars(rename = "ResolveAttachmentRequest")]
struct ResolveAttachmentRequestWire {
    #[serde(flatten)]
    pub media: MediaRef,
    #[serde(default)]
    pub expires_in: Option<i32>,
}

/// Explicit publication intent. Only validated avatar images become public.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "UploadPurpose", rename_all = "camelCase")]
#[schemars(rename = "UploadPurpose")]
enum UploadPurposeWire {
    General,
    Avatar,
    Image,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "UploadOptions",
    rename_all = "camelCase",
    default,
    deny_unknown_fields
)]
#[schemars(rename = "UploadOptions")]
struct UploadOptionsWire {
    /// Optional host-assigned handle for cancelling an active upload on this login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer_id: Option<String>,
    pub chunk_size: usize,
    pub purpose: UploadPurpose,
}

impl Default for UploadOptionsWire {
    fn default() -> Self {
        let UploadOptions {
            transfer_id,
            chunk_size,
            purpose,
        } = UploadOptions::default();
        Self {
            transfer_id,
            chunk_size,
            purpose,
        }
    }
}

/// 单条缓存记录（展示层可用 `local_path` 拼 `file://`）
#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaCacheEntryVo")]
struct MediaCacheEntryVoWire {
    pub file_id: String,
    pub local_path: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub size_bytes: i64,
    pub updated_at_ms: i64,
}

/// 本地媒体缓存空间概览（供设置页 / 清理 UI）。
#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaCacheStatsVo")]
struct MediaCacheStatsVoWire {
    /// 当前实际使用的根目录（绝对路径）
    pub effective_root: String,
    /// 与 SQLite 库文件同级的默认目录（未自定义 `cache_root` 时与 effective 相同）
    pub default_root: String,
    /// 实际生效的容量上限（字节）。未设置时为默认上限 [`DEFAULT_MEDIA_CACHE_MAX_BYTES`]。
    pub max_bytes: u64,
    /// 容量上限是否为默认值（用户没有设置过）。
    #[serde(default)]
    pub max_bytes_is_default: bool,
    pub total_bytes: i64,
    pub entry_count: i64,
}

/// 「保存到本机」的目标目录（设置页「下载位置」）。
#[derive(Serialize, Deserialize)]
#[serde(remote = "UserDownloadDirectoryVo", rename_all = "camelCase")]
struct UserDownloadDirectoryVoWire {
    /// 实际生效的目录（绝对路径）。
    pub directory: String,
    /// 平台默认目录（未自选时生效）：桌面为系统「下载」下的子目录，Android 为
    /// 共享存储 `Download/` 下的子目录，iOS 为「文件」App 可见的 `Documents/` 下的子目录。
    pub default_directory: String,
    /// 用户自选的目录；未自选为 `None`。
    #[serde(default)]
    pub custom_directory: Option<String>,
    pub is_custom: bool,
    /// 默认目录里的子文件夹名。
    pub subfolder: String,
}

/// 一次「保存到本机」的结果。
#[derive(Serialize, Deserialize)]
#[serde(remote = "UserFileDownloadResultVo", rename_all = "camelCase")]
struct UserFileDownloadResultVoWire {
    /// 保存后的文件（绝对路径）。
    pub path: String,
    /// 文件所在目录。
    pub directory: String,
    /// 实际文件名（同名时带 ` (n)` 后缀）。
    pub file_name: String,
    pub size_bytes: u64,
    /// 取自本地媒体缓存（没有走网络）。
    pub from_cache: bool,
    pub download_key: String,
}

/// 已下载字节数；`total` 来自 Content-Length 或本地文件大小（可能为 `None`）。
#[derive(Serialize, Deserialize)]
#[serde(remote = "FileDownloadProgress", rename_all = "camelCase")]
struct FileDownloadProgressWire {
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaProgressiveStage", rename_all = "snake_case")]
enum MediaProgressiveStageWire {
    Placeholder,
    Blurhash,
    Thumbnail,
    LowResolution,
    FullResolution,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DownloadManifestState", rename_all = "snake_case")]
enum DownloadManifestStateWire {
    Initiating,
    Downloading,
    Completed,
    Failed,
    Aborted,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "UploadSourceKind", rename_all = "snake_case")]
enum UploadSourceKindWire {
    StableFile,
    SpoolFile,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "UploadManifestState", rename_all = "snake_case")]
enum UploadManifestStateWire {
    Initiating,
    Uploading,
    Completing,
    Completed,
    Failed,
    Aborted,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DirectUploadTransportKindVo", rename_all = "snake_case")]
enum DirectUploadTransportKindVoWire {
    SinglePut,
    MultipartPut,
}

model_wire!(MediaAccessUrl, MediaAccessUrlWire);
model_wire!(MediaResolvedAccess, MediaResolvedAccessWire);
model_wire!(MediaDestinationKind, MediaDestinationKindWire);
model_wire!(MediaDestinationDescriptor, MediaDestinationDescriptorWire);
model_wire!(RenderableMediaKind, RenderableMediaKindWire);
model_wire!(RenderableMedia, RenderableMediaWire);
model_wire!(UploadedMedia, UploadedMediaWire);
model_wire!(MediaUploadRecovery, MediaUploadRecoveryWire);
model_wire!(MediaRef, MediaRefWire);
model_wire!(ResolveAttachmentRequest, ResolveAttachmentRequestWire);
model_wire!(UploadPurpose, UploadPurposeWire);
model_wire!(UploadOptions, UploadOptionsWire);
model_json!(MediaCacheEntryVo, MediaCacheEntryVoWire);
model_json!(MediaCacheStatsVo, MediaCacheStatsVoWire);
model_json!(UserDownloadDirectoryVo, UserDownloadDirectoryVoWire);
model_json!(UserFileDownloadResultVo, UserFileDownloadResultVoWire);
model_json!(FileDownloadProgress, FileDownloadProgressWire);
model_json!(MediaProgressiveStage, MediaProgressiveStageWire);
model_json!(DownloadManifestState, DownloadManifestStateWire);
model_json!(UploadSourceKind, UploadSourceKindWire);
model_json!(UploadManifestState, UploadManifestStateWire);
model_json!(DirectUploadTransportKindVo, DirectUploadTransportKindVoWire);

/// Where a message's media comes from: `{"kind": "path", "value": "/tmp/a.png"}`.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MediaSource")]
struct MediaSourceWire {
    kind: MediaSourceKindWire,
    /// The uploaded id (`uploaded`), local path (`path`), platform URI (`uri`), or `blob:` / `data:` URL (`blob`).
    value: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MediaSourceKind")]
enum MediaSourceKindWire {
    Uploaded,
    Path,
    Uri,
    Blob,
}

impl Serialize for MediaSource {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let kind = match self {
            Self::Uploaded { .. } => MediaSourceKindWire::Uploaded,
            Self::Path(_) => MediaSourceKindWire::Path,
            Self::Uri(_) => MediaSourceKindWire::Uri,
            Self::Blob(_) => MediaSourceKindWire::Blob,
        };
        MediaSourceWire {
            kind,
            value: self.locator().to_string(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MediaSource {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let MediaSourceWire { kind, value } = MediaSourceWire::deserialize(deserializer)?;
        Ok(match kind {
            MediaSourceKindWire::Uploaded => Self::Uploaded { id: value },
            MediaSourceKindWire::Path => Self::Path(value),
            MediaSourceKindWire::Uri => Self::Uri(value),
            MediaSourceKindWire::Blob => Self::Blob(value),
        })
    }
}

impl JsonSchema for MediaSource {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        MediaSourceWire::schema_name()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        MediaSourceWire::schema_id()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        MediaSourceWire::json_schema(generator)
    }
}
