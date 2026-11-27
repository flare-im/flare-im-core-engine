//! 「保存到本机」：一条消息里哪些媒体可以存、存成什么名字、按哪个下载键记下。各端不再自己从
//! 消息内容里挑 fileId、拼文件名。
//!
//! fileId 只取自消息记录里的存储 id，不从地址里猜；没有存储 id 时才用通过校验的 http(s) 地址。
//! 图片存成 `IMG_`、视频 `VID_`、语音 `AUD_` 加 `yyyyMMdd_HHmmss`（本机时区），文件用发送方给的
//! 名字去掉目录。下载键取 fileId，没有就取地址。

use serde::{Deserialize, Serialize};

use crate::domain::content::Elem;
use crate::domain::content::message_elem::ImageInfoElem;

/// `media.save_message_media` 请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMessageMediaRequest {
    /// 消息的客户端或服务端 id。
    pub message_id: String,
    /// 多图消息里要存的那一张（按显示顺序）；缺省时存全部。
    #[serde(default)]
    pub image_index: Option<u32>,
}

/// 一次保存落到哪里（[`crate::domain::UserFileDownloadResultVo`] 的同形值）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMediaFile {
    pub path: String,
    pub directory: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub from_cache: bool,
    pub download_key: String,
}

/// `media.save_message_media` 应答：每个存下的文件一条，按消息里的顺序。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMessageMediaResponse {
    pub saved: Vec<SavedMediaFile>,
}

/// `media.saved_key` 请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSavedKeyRequest {
    pub message_id: String,
}

/// `media.saved_key` 应答：时间线上按它查这条消息是否已存（`media.user_download_get_saved_path`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSavedKeyResponse {
    /// 单张图片、视频、文件才有；多图逐张保存，不单独记状态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_key: Option<String>,
}

/// 一次保存向 `media.download_to_user_directory` 要什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSaveTarget {
    pub file_id: Option<String>,
    pub source_url: Option<String>,
    pub file_name: String,
}

impl MediaSaveTarget {
    /// 存储 id，没有就用地址。
    pub fn download_key(&self) -> String {
        self.file_id
            .clone()
            .or_else(|| self.source_url.clone())
            .unwrap_or_default()
    }
}

/// 消息内容 `content` 里要存的媒体：多图按 `image_index` 取一张或全部，其余消息最多一条。
/// `stamp` 是 `yyyyMMdd_HHmmss`。没有可存的内容时为空。
pub fn media_save_targets(
    content: Option<&Elem>,
    image_index: Option<u32>,
    stamp: &str,
) -> Vec<MediaSaveTarget> {
    let image_name = format!("IMG_{stamp}");
    match content {
        Some(Elem::ImageGroup(group)) => group
            .images
            .iter()
            .enumerate()
            .filter(|(index, _)| image_index.is_none_or(|wanted| wanted as usize == *index))
            .filter_map(|(_, info)| image_target(info, &image_name))
            .collect(),
        Some(Elem::Image(image)) => image
            .source
            .as_ref()
            .and_then(|info| image_target(info, &image_name))
            .into_iter()
            .collect(),
        Some(Elem::Video(video)) => {
            let source = video.source.as_ref();
            target(
                [
                    video.video_id.as_str(),
                    source.map_or("", |s| s.uuid.as_str()),
                ],
                source.map_or("", |s| s.url.as_str()),
                format!("VID_{stamp}"),
            )
            .into_iter()
            .collect()
        }
        Some(Elem::Audio(audio)) => {
            let source = audio.source.as_ref();
            target(
                [
                    audio.audio_id.as_str(),
                    source.map_or("", |s| s.uuid.as_str()),
                ],
                source.map_or("", |s| s.url.as_str()),
                format!("AUD_{stamp}"),
            )
            .into_iter()
            .collect()
        }
        Some(Elem::File(file)) => target(
            [file.file_id.as_str(), ""],
            &file.url,
            bare_file_name(&file.file_name),
        )
        .into_iter()
        .collect(),
        _ => Vec::new(),
    }
}

/// 时间线上记保存状态用的下载键：单张图片、视频、文件才有（多图逐张存，语音不显示保存状态）。
pub fn media_saved_key(content: Option<&Elem>) -> Option<String> {
    match content {
        Some(Elem::Image(_) | Elem::Video(_) | Elem::File(_)) => media_save_targets(content, None, "")
            .first()
            .map(MediaSaveTarget::download_key)
            .filter(|key| !key.is_empty()),
        _ => None,
    }
}

fn image_target(info: &ImageInfoElem, name: &str) -> Option<MediaSaveTarget> {
    target(
        [info.image_id.as_str(), info.uuid.as_str()],
        &info.url,
        name.to_string(),
    )
}

fn target(ids: [&str; 2], url: &str, file_name: String) -> Option<MediaSaveTarget> {
    if let Some(id) = ids.iter().map(|id| id.trim()).find(|id| !id.is_empty()) {
        return Some(MediaSaveTarget {
            file_id: Some(id.to_string()),
            source_url: None,
            file_name,
        });
    }
    let url = url.trim();
    is_web_address(url).then(|| MediaSaveTarget {
        file_id: None,
        source_url: Some(url.to_string()),
        file_name,
    })
}

/// 消息里写的地址是发送方的文本：只接受没有空白的 http(s) 地址。
fn is_web_address(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|host| !host.is_empty() && !host.starts_with('/'))
        && !url.chars().any(char::is_whitespace)
}

/// 发送方可能在文件名前带了目录。
fn bare_file_name(raw: &str) -> String {
    raw.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::content::message_elem::{FileElem, ImageGroupElem};

    fn info(image_id: &str, uuid: &str, url: &str) -> ImageInfoElem {
        ImageInfoElem {
            uuid: uuid.into(),
            image_id: image_id.into(),
            url: url.into(),
            mime_type: String::new(),
            size: 0,
            width: 0,
            height: 0,
            format: 0,
            animated: false,
            blurhash: String::new(),
        }
    }

    #[test]
    fn album_saves_each_picture_by_position_and_has_no_saved_key() {
        let album = Elem::ImageGroup(ImageGroupElem {
            images: vec![
                info("a", "", ""),
                info("", "b", ""),
                info("", "", "javascript:alert(1)"),
            ],
            description: String::new(),
            metadata: Default::default(),
        });
        let all = media_save_targets(Some(&album), None, "20261127_101500");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].file_name, "IMG_20261127_101500");
        assert_eq!(
            media_save_targets(Some(&album), Some(1), "x")[0]
                .file_id
                .as_deref(),
            Some("b")
        );
        assert_eq!(media_saved_key(Some(&album)), None);
    }

    #[test]
    fn file_keeps_its_bare_name_and_falls_back_to_a_web_address() {
        let file = Elem::File(FileElem {
            file_id: String::new(),
            file_name: "../docs\\report.pdf".into(),
            mime_type: String::new(),
            file_size: 0,
            url: "https://cdn.example/r.pdf".into(),
            description: String::new(),
        });
        let only = &media_save_targets(Some(&file), None, "x")[0];
        assert_eq!(only.file_name, "report.pdf");
        assert_eq!(only.file_id, None);
        assert_eq!(
            media_saved_key(Some(&file)).as_deref(),
            Some("https://cdn.example/r.pdf")
        );
    }
}
