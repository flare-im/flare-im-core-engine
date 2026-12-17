#[derive(Debug, Clone)]
pub struct ImageInfoElem {
    pub uuid: String,
    /// 媒体存储侧稳定 id（与 proto `ImageInfo.image_id` 一致；展示时走 GetFileUrl）
    pub image_id: String,
    pub url: String,
    pub mime_type: String,
    pub size: i64,
    pub width: i32,
    pub height: i32,
    /// 与 proto `ImageInfo.format` 一致（`ImageFormat` 枚举整型）
    pub format: flare_im_core_protocol::common::ImageFormat,
    pub animated: bool,
    pub blurhash: String,
    /// This device's cached copy of the file: projected by the core on read, never part of the
    /// message record (the wire neither carries nor accepts it).
    pub local_path: Option<String>,
    /// The blurhash decoded into a tiny `data:image/bmp` picture to draw until the file loads:
    /// projected on read like `local_path`.
    pub placeholder_data_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct VideoInfoElem {
    pub uuid: String,
    pub url: String,
    pub mime_type: String,
    pub size: i64,
    pub duration_ms: i64,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone)]
pub struct AudioInfoElem {
    pub uuid: String,
    pub url: String,
    pub mime_type: String,
    pub size: i64,
    pub duration_ms: i64,
}

#[derive(Debug, Clone)]
pub struct ImageElem {
    pub source: Option<ImageInfoElem>,
    pub thumbnail: Option<ImageInfoElem>,
    pub description: String,
    /// 动图时长（毫秒），可选
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct VideoElem {
    pub video_id: String,
    pub source: Option<VideoInfoElem>,
    pub cover: Option<ImageInfoElem>,
    pub description: String,
    /// This device's cached copy of the file: projected by the core on read, never part of the
    /// message record (the wire neither carries nor accepts it).
    pub local_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AudioElem {
    pub audio_id: String,
    pub source: Option<AudioInfoElem>,
    pub description: String,
    /// This device's cached copy of the file: projected by the core on read, never part of the
    /// message record (the wire neither carries nor accepts it).
    pub local_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FileElem {
    pub file_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub file_size: i64,
    pub url: String,
    pub description: String,
    /// This device's cached copy of the file: projected by the core on read, never part of the
    /// message record (the wire neither carries nor accepts it).
    pub local_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StickerElem {
    pub sticker_id: String,
    pub package_id: String,
    pub url: String,
    pub width: i32,
    pub height: i32,
    /// 如 webp、png（JSON 键 `format`）
    pub format: String,
    pub extra: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ImageGroupElem {
    pub images: Vec<ImageInfoElem>,
    pub thumbnails: Vec<ImageGroupThumbnailElem>,
    pub description: String,
    pub metadata: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ImageGroupThumbnailElem {
    pub image_index: u32,
    pub thumbnail: ImageInfoElem,
}

/// 与 `LocationContent` / 业务 `LocationMessageContent` 对齐（JSON camelCase）
#[derive(Debug, Clone)]
pub struct LocationElem {
    pub latitude: f64,
    pub longitude: f64,
    pub title: String,
    pub address: String,
    pub zoom: Option<u8>,
    pub snapshot_url: Option<String>,
    pub snapshot_local_path: Option<String>,
}

/// 是否按「动图」展示（GIF/APNG/animated 标记等）
pub fn image_info_elem_is_motion(s: &ImageInfoElem) -> bool {
    if s.animated {
        return true;
    }
    if s.format == flare_im_core_protocol::common::ImageFormat::Gif
        || s.format == flare_im_core_protocol::common::ImageFormat::Apng
    {
        return true;
    }
    let m = s.mime_type.to_lowercase();
    m.contains("gif") || m.contains("apng")
}

/// `ImageContent` 层级：源图是否为动图类
pub fn image_elem_is_motion(i: &ImageElem) -> bool {
    i.source.as_ref().is_some_and(image_info_elem_is_motion)
}
