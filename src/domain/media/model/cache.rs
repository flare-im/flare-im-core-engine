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
        Elem::ImageGroup(album) => album
            .images
            .iter()
            .chain(album.thumbnails.iter().map(|entry| &entry.thumbnail))
            .map(picture)
            .collect(),
        Elem::Forward(forward) => forward
            .items
            .iter()
            .filter_map(|item| item.content.as_deref())
            .flat_map(message_media_file_ids)
            .collect(),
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

/// Visits every media item of `content` that can show this device's copy, with its file id and
/// its `local_path`: picture, thumbnail and album pictures, video and cover, voice, file, and the
/// same inside a forwarded record's items (a record shows them too).
pub fn visit_media_local_paths(
    content: &mut Elem,
    visit: &mut dyn FnMut(&str, &mut Option<String>),
) {
    fn picture(info: &mut ImageInfoElem, visit: &mut dyn FnMut(&str, &mut Option<String>)) {
        visit(&info.image_id, &mut info.local_path);
    }
    match content {
        Elem::Image(image) => {
            for info in image.source.iter_mut().chain(image.thumbnail.iter_mut()) {
                picture(info, visit);
            }
        }
        Elem::ImageGroup(album) => album
            .images
            .iter_mut()
            .chain(
                album
                    .thumbnails
                    .iter_mut()
                    .map(|entry| &mut entry.thumbnail),
            )
            .for_each(|info| picture(info, visit)),
        Elem::Video(video) => {
            visit(&video.video_id, &mut video.local_path);
            if let Some(cover) = video.cover.as_mut() {
                picture(cover, visit);
            }
        }
        Elem::Audio(audio) => visit(&audio.audio_id, &mut audio.local_path),
        Elem::File(file) => visit(&file.file_id, &mut file.local_path),
        Elem::Forward(forward) => {
            for item in &mut forward.items {
                if let Some(inner) = item.content.as_deref_mut() {
                    visit_media_local_paths(inner, visit);
                }
            }
        }
        _ => {}
    }
}

/// What a timeline row shows without being opened and is not on this device yet, as (file id,
/// size the message states): the picture's thumbnail (the picture itself when it has none),
/// album pictures and their thumbnails, a video's cover and a voice message. A video or file is fetched when opened.
pub fn row_media_to_prefetch(content: &Elem) -> Vec<(&str, u64)> {
    fn missing<'a>(id: &'a str, size: i64, local_path: &Option<String>) -> Option<(&'a str, u64)> {
        (!id.trim().is_empty() && local_path.is_none())
            .then(|| (id, u64::try_from(size).unwrap_or(0)))
    }
    fn picture(info: &ImageInfoElem) -> Option<(&str, u64)> {
        missing(&info.image_id, info.size, &info.local_path)
    }
    match content {
        Elem::Image(image) => image
            .thumbnail
            .as_ref()
            .filter(|thumbnail| !thumbnail.image_id.trim().is_empty())
            .or(image.source.as_ref())
            .and_then(picture)
            .into_iter()
            .collect(),
        Elem::ImageGroup(album) => album
            .thumbnails
            .iter()
            .map(|entry| &entry.thumbnail)
            .chain(&album.images)
            .filter_map(picture)
            .collect(),
        Elem::Video(video) => video.cover.as_ref().and_then(picture).into_iter().collect(),
        Elem::Audio(audio) => missing(
            &audio.audio_id,
            audio.source.as_ref().map_or(0, |source| source.size),
            &audio.local_path,
        )
        .into_iter()
        .collect(),
        _ => Vec::new(),
    }
}

/// What a gallery shows of a row at full size and is not on this device yet, as (file id, size the
/// message states): a picture's original and album pictures.
pub fn row_gallery_originals(content: &Elem) -> Vec<(&str, u64)> {
    fn missing(info: &ImageInfoElem) -> Option<(&str, u64)> {
        (!info.image_id.trim().is_empty() && info.local_path.is_none()).then(|| {
            (
                info.image_id.as_str(),
                u64::try_from(info.size).unwrap_or(0),
            )
        })
    }
    match content {
        Elem::Image(image) => image.source.iter().filter_map(missing).collect(),
        Elem::ImageGroup(album) => album.images.iter().filter_map(missing).collect(),
        _ => Vec::new(),
    }
}

/// Whether a gallery pages through this row: a picture or an album.
pub fn row_is_gallery_picture(content: &Elem) -> bool {
    matches!(content, Elem::Image(_) | Elem::ImageGroup(_))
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

/// A local public media key as seen by one account session's cache watch.
#[derive(Debug, Clone)]
pub struct MediaCacheWatchSnapshot {
    pub subscription_id: String,
    pub session_generation: u64,
    pub media_key: String,
    pub revision: u64,
    pub entry: Option<MediaCacheEntryVo>,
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
