//! 媒体本地缓存（file_id ↔ 磁盘路径），与 SQLite `media_local_cache` 表对应。

use crate::domain::content::Elem;
use crate::domain::content::model::message_elem::ImageInfoElem;

/// The cache keys of a message's own media (picture and thumbnail, album pictures, video and
/// cover, voice, file): what a recall or delete drops from this device's cache. Copies of the
/// same file in other messages are fetched again when shown; nothing is reference counted.
pub fn message_media_file_ids(content: &Elem) -> Vec<&str> {
    fn picture(info: &ImageInfoElem) -> &str {
        &info.image_id
    }
    let mut ids: Vec<&str> = match content {
        Elem::Image(image) => image
            .source
            .iter()
            .chain(&image.thumbnail)
            .map(picture)
            .collect(),
        Elem::ImageGroup(album) => album.images.iter().map(picture).collect(),
        Elem::Video(video) => std::iter::once(video.video_id.as_str())
            .chain(video.cover.as_ref().map(picture))
            .collect(),
        Elem::Audio(audio) => vec![audio.audio_id.as_str()],
        Elem::File(file) => vec![file.file_id.as_str()],
        _ => Vec::new(),
    };
    ids.retain(|id| !id.trim().is_empty());
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// 单条缓存记录（展示层可用 `local_path` 拼 `file://`）
#[derive(Debug, Clone)]
pub struct MediaCacheEntryVo {
    pub file_id: String,
    pub local_path: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub updated_at_ms: i64,
}

/// 本地媒体缓存空间概览（供设置页 / 清理 UI）。
#[derive(Debug, Clone)]
pub struct MediaCacheStatsVo {
    /// 当前实际使用的根目录（绝对路径）
    pub effective_root: String,
    /// 与 SQLite 库文件同级的默认目录（未自定义 `cache_root` 时与 effective 相同）
    pub default_root: String,
    /// 实际生效的容量上限（字节）。未设置时为默认上限 [`DEFAULT_MEDIA_CACHE_MAX_BYTES`]。
    pub max_bytes: u64,
    /// 容量上限是否为默认值（用户没有设置过）。
    pub max_bytes_is_default: bool,
    pub total_bytes: i64,
    pub entry_count: i64,
}

/// 媒体缓存未设置容量上限时的默认上限（1 GiB）：显示过的图片会自动进缓存，
/// 没有上限缓存会一直长。
pub const DEFAULT_MEDIA_CACHE_MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// 「保存到本机」的目标目录（设置页「下载位置」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserDownloadDirectoryVo {
    /// 实际生效的目录（绝对路径）。
    pub directory: String,
    /// 平台默认目录（未自选时生效）：桌面为系统「下载」下的子目录，Android 为
    /// 共享存储 `Download/` 下的子目录，iOS 为「文件」App 可见的 `Documents/` 下的子目录。
    pub default_directory: String,
    /// 用户自选的目录；未自选为 `None`。
    pub custom_directory: Option<String>,
    pub is_custom: bool,
    /// 默认目录里的子文件夹名。
    pub subfolder: String,
}

/// 一次「保存到本机」的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserFileDownloadResultVo {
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
