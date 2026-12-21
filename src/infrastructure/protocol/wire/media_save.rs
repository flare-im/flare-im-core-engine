//! JSON representation at the Core binding boundary.

use serde::{Deserialize, Serialize};

use crate::domain::media::model::save::*;

/// `media.save_message_media` 与 `media.save_plan` 的请求。
#[derive(Serialize, Deserialize)]
#[serde(remote = "SaveMessageMediaRequest", rename_all = "camelCase")]
struct SaveMessageMediaRequestWire {
    /// 消息的客户端或服务端 id。
    pub message_id: String,
    /// 多图消息里要存的那一张（按显示顺序）；缺省时存全部。
    #[serde(default)]
    pub image_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_directory: Option<String>,
}

/// 一次保存落到哪里（[`crate::domain::UserFileDownloadResultVo`] 的同形值）。
#[derive(Serialize, Deserialize)]
#[serde(remote = "SavedMediaFile", rename_all = "camelCase")]
struct SavedMediaFileWire {
    pub path: String,
    pub directory: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub from_cache: bool,
    pub download_key: String,
}

/// `media.save_message_media` 应答：每个存下的文件一条，按消息里的顺序。
#[derive(Serialize, Deserialize)]
#[serde(remote = "SaveMessageMediaResponse", rename_all = "camelCase")]
struct SaveMessageMediaResponseWire {
    pub saved: Vec<SavedMediaFile>,
}

/// `media.saved_key` 请求。
#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaSavedKeyRequest", rename_all = "camelCase")]
struct MediaSavedKeyRequestWire {
    pub message_id: String,
}

/// `media.saved_key` 应答：时间线上按它查这条消息是否已存（`media.user_download_get_saved_path`）。
#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaSavedKeyResponse", rename_all = "camelCase")]
struct MediaSavedKeyResponseWire {
    /// 单张图片、视频、文件才有；多图逐张保存，不单独记状态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_key: Option<String>,
}

/// 一项要存的媒体是什么。
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "MediaSaveKind", rename_all = "camelCase")]
enum MediaSaveKindWire {
    Image,
    Video,
    Audio,
    File,
}

/// 「保存到本机」的一项：原生端交给 `media.download_to_user_directory`，浏览器按
/// `url`（或用 `fileId` 换来的地址）下载。
#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaSavePlanItem", rename_all = "camelCase")]
struct MediaSavePlanItemWire {
    /// 存储 id；有它时不看地址。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    /// 没有存储 id 时通过校验的 http(s) 地址。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub file_name: String,
    /// 记下这次保存用的键：存储 id，没有就是地址。
    pub download_key: String,
    pub kind: MediaSaveKind,
}

/// `media.save_plan` 应答：按消息里的顺序；没有可存的内容时为空。
#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaSavePlanResponse", rename_all = "camelCase")]
struct MediaSavePlanResponseWire {
    pub items: Vec<MediaSavePlanItem>,
}

model_json!(SaveMessageMediaRequest, SaveMessageMediaRequestWire);
model_json!(SavedMediaFile, SavedMediaFileWire);
model_json!(SaveMessageMediaResponse, SaveMessageMediaResponseWire);
model_json!(MediaSavedKeyRequest, MediaSavedKeyRequestWire);
model_json!(MediaSavedKeyResponse, MediaSavedKeyResponseWire);
model_wire!(MediaSaveKind, MediaSaveKindWire);
model_json!(MediaSavePlanItem, MediaSavePlanItemWire);
model_json!(MediaSavePlanResponse, MediaSavePlanResponseWire);
