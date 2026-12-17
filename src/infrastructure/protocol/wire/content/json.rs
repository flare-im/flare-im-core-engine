//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::content::model::message_elem::{
    AppCardActionElem, AppCardElem, AudioElem, AudioInfoElem, CardElem, CustomElem, Elem,
    EmojiElem, FileElem, ForwardElem, ForwardItemElem, ImageElem, ImageGroupElem,
    ImageGroupThumbnailElem, ImageInfoElem, LinkCardElem, LocationElem, MentionElem,
    MessagePreviewElem, NotificationElem, PlaceholderElem, QuoteElem, RichTextElem, StickerElem,
    SystemElem, TextElem, ThreadElem, VideoElem, VideoInfoElem,
};
use crate::domain::content::policy::rich_doc_v2::from_markdown::{InlineMark, InlineNode};
use std::collections::HashMap;

use flare_im_core_protocol::common::{ForwardMode, ImageFormat, MentionType, MessageType};

mod enum_code {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer, T: Copy + Into<i32>>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32((*value).into())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>, T: TryFrom<i32>>(
        deserializer: D,
    ) -> Result<T, D::Error> {
        let code = i32::deserialize(deserializer)?;
        T::try_from(code).map_err(|_| {
            serde::de::Error::custom(format!(
                "unknown {} value {code}",
                std::any::type_name::<T>()
            ))
        })
    }
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MentionElem", rename_all = "camelCase")]
#[schemars(rename = "MentionElem")]
struct MentionElemWire {
    #[serde(with = "enum_code")]
    #[schemars(with = "i32")]
    pub r#type: MentionType,
    pub user_id: String,
    pub user_ids: Vec<String>,
    pub role_id: String,
    pub start: i32,
    pub length: i32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessagePreviewElem", rename_all = "camelCase")]
#[schemars(rename = "MessagePreviewElem")]
struct MessagePreviewElemWire {
    pub message_id: String,
    pub sender_id: String,
    #[serde(with = "enum_code")]
    #[schemars(with = "i32")]
    pub r#type: MessageType,
    pub text: String,
    /// 毫秒时间戳
    pub time: u64,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "TextElem", rename_all = "camelCase")]
#[schemars(rename = "TextElem")]
struct TextElemWire {
    pub text: String,
    pub mentions: Vec<MentionElem>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "EmojiElem", rename_all = "camelCase")]
#[schemars(rename = "EmojiElem")]
struct EmojiElemWire {
    pub emoji: String,
    pub description: String,
    pub extra: std::collections::HashMap<String, String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "QuoteElem", rename_all = "camelCase")]
#[schemars(rename = "QuoteElem")]
struct QuoteElemWire {
    pub quoted_message_id: String,
    pub quoted_sender_id: String,
    pub quoted_text_preview: String,
    pub quoted_content: Option<Box<Elem>>,
    pub current_content: Option<Box<Elem>>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ForwardItemElem", rename_all = "camelCase")]
#[schemars(rename = "ForwardItemElem")]
struct ForwardItemElemWire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sender_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sender_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_message_time_ms: Option<u64>,
    #[serde(with = "enum_code")]
    #[schemars(with = "i32")]
    pub message_type: MessageType,
    pub plain_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Box<Elem>>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ForwardElem", rename_all = "camelCase")]
#[schemars(rename = "ForwardElem")]
struct ForwardElemWire {
    /// `ForwardMode` 枚举值（与 proto 一致）
    #[serde(with = "enum_code")]
    #[schemars(with = "i32")]
    pub mode: ForwardMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub items: Vec<ForwardItemElem>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ThreadElem", rename_all = "camelCase")]
#[schemars(rename = "ThreadElem")]
struct ThreadElemWire {
    pub thread_id: String,
    pub thread_title: String,
    pub root_content: Option<Box<Elem>>,
    pub metadata: std::collections::HashMap<String, String>,
}

/// 与 `RichTextContent` 一致：Rich Doc JSON 主存储 + 必填 `plain_text`
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "RichTextElem", rename_all = "camelCase")]
#[schemars(rename = "RichTextElem")]
struct RichTextElemWire {
    pub doc_json: String,
    pub content_schema: String,
    pub plain_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_format_version: Option<i32>,
    #[serde(default)]
    pub source_payload: std::collections::HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// SDK 派生检索串（可选；与 proto `search_text` 对齐）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_text: Option<String>,
    /// SDK 派生渲染提示 JSON 字符串（可选）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_hints_json: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ImageInfoElem", rename_all = "camelCase")]
#[schemars(rename = "ImageInfoElem")]
struct ImageInfoElemWire {
    pub uuid: String,
    /// 媒体存储侧稳定 id（与 proto `ImageInfo.image_id` 一致；展示时走 GetFileUrl）
    #[serde(default)]
    pub image_id: String,
    pub url: String,
    pub mime_type: String,
    pub size: i64,
    pub width: i32,
    pub height: i32,
    /// 与 proto `ImageInfo.format` 一致（`ImageFormat` 枚举整型）
    #[serde(default, with = "enum_code")]
    #[schemars(with = "i32")]
    pub format: ImageFormat,
    #[serde(default)]
    pub animated: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub blurhash: String,
    /// This device's cached copy: written by the core on read, never accepted on input.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    /// The blurhash as a tiny `data:image/bmp` picture: written by the core on read, never
    /// accepted on input.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub placeholder_data_url: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "VideoInfoElem", rename_all = "camelCase")]
#[schemars(rename = "VideoInfoElem")]
struct VideoInfoElemWire {
    pub uuid: String,
    pub url: String,
    pub mime_type: String,
    pub size: i64,
    pub duration_ms: i64,
    pub width: i32,
    pub height: i32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "AudioInfoElem", rename_all = "camelCase")]
#[schemars(rename = "AudioInfoElem")]
struct AudioInfoElemWire {
    pub uuid: String,
    pub url: String,
    pub mime_type: String,
    pub size: i64,
    pub duration_ms: i64,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ImageElem", rename_all = "camelCase")]
#[schemars(rename = "ImageElem")]
struct ImageElemWire {
    pub source: Option<ImageInfoElem>,
    pub thumbnail: Option<ImageInfoElem>,
    pub description: String,
    /// 动图时长（毫秒），可选
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "VideoElem", rename_all = "camelCase")]
#[schemars(rename = "VideoElem")]
struct VideoElemWire {
    pub video_id: String,
    pub source: Option<VideoInfoElem>,
    pub cover: Option<ImageInfoElem>,
    pub description: String,
    /// This device's cached copy: written by the core on read, never accepted on input.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "AudioElem", rename_all = "camelCase")]
#[schemars(rename = "AudioElem")]
struct AudioElemWire {
    pub audio_id: String,
    pub source: Option<AudioInfoElem>,
    pub description: String,
    /// This device's cached copy: written by the core on read, never accepted on input.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "FileElem", rename_all = "camelCase")]
#[schemars(rename = "FileElem")]
struct FileElemWire {
    pub file_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub file_size: i64,
    pub url: String,
    pub description: String,
    /// This device's cached copy: written by the core on read, never accepted on input.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "StickerElem", rename_all = "camelCase")]
#[schemars(rename = "StickerElem")]
struct StickerElemWire {
    pub sticker_id: String,
    #[serde(default)]
    pub package_id: String,
    pub url: String,
    pub width: i32,
    pub height: i32,
    /// 如 webp、png（JSON 键 `format`）
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub extra: std::collections::HashMap<String, String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ImageGroupElem", rename_all = "camelCase")]
#[schemars(rename = "ImageGroupElem")]
struct ImageGroupElemWire {
    pub images: Vec<ImageInfoElem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thumbnails: Vec<ImageGroupThumbnailElem>,
    pub description: String,
    pub metadata: std::collections::HashMap<String, String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ImageGroupThumbnailElem", rename_all = "camelCase")]
#[schemars(rename = "ImageGroupThumbnailElem")]
struct ImageGroupThumbnailElemWire {
    pub image_index: u32,
    pub thumbnail: ImageInfoElem,
}

/// 与 `LocationContent` / 业务 `LocationMessageContent` 对齐（JSON camelCase）
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "LocationElem", rename_all = "camelCase")]
#[schemars(rename = "LocationElem")]
struct LocationElemWire {
    pub latitude: f64,
    pub longitude: f64,
    pub title: String,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_local_path: Option<String>,
}

/// 与 `CardContent` 一致；JSON camelCase（如 `cardType`）
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "CardElem", rename_all = "camelCase")]
#[schemars(rename = "CardElem")]
struct CardElemWire {
    #[serde(default)]
    pub card_type: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub avatar: String,
    #[serde(default)]
    pub extra: std::collections::HashMap<String, String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "LinkCardElem", rename_all = "camelCase")]
#[schemars(rename = "LinkCardElem")]
struct LinkCardElemWire {
    pub url: String,
    pub title: String,
    pub description: String,
    pub thumbnail_url: String,
    pub site_name: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "SystemElem", rename_all = "camelCase")]
#[schemars(rename = "SystemElem")]
struct SystemElemWire {
    pub event_kind: String,
    pub body: String,
    pub data: std::collections::HashMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub payload: Vec<u8>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "NotificationElem", rename_all = "camelCase")]
#[schemars(rename = "NotificationElem")]
struct NotificationElemWire {
    pub title: String,
    pub body: String,
    pub notification_type: String,
    pub data: std::collections::HashMap<String, String>,
    pub target_user_ids: Vec<String>,
    pub target_role_id: String,
    pub notify_all: bool,
    pub persistent: bool,
    pub show_in_list: bool,
    pub show_badge: bool,
    pub play_sound: bool,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "AppCardActionElem", rename_all = "camelCase")]
#[schemars(rename = "AppCardActionElem")]
struct AppCardActionElemWire {
    pub id: String,
    pub label: String,
    pub action_type: String,
    pub target: String,
    pub attributes: std::collections::HashMap<String, String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "AppCardElem", rename_all = "camelCase")]
#[schemars(rename = "AppCardElem")]
struct AppCardElemWire {
    pub app_id: String,
    pub card_type: String,
    pub title: String,
    pub subtitle: String,
    pub summary: String,
    pub thumbnail_url: String,
    pub payload_schema: String,
    pub payload: Vec<u8>,
    pub actions: Vec<AppCardActionElem>,
    pub attributes: std::collections::HashMap<String, String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "CustomElem", rename_all = "camelCase")]
#[schemars(rename = "CustomElem")]
struct CustomElemWire {
    pub r#type: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub payload: Vec<u8>,
    pub description: String,
    pub metadata: std::collections::HashMap<String, String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "PlaceholderElem", rename_all = "camelCase")]
#[schemars(rename = "PlaceholderElem")]
struct PlaceholderElemWire {
    pub reason: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub payload: Vec<u8>,
    pub fallback_text: String,
    pub metadata: std::collections::HashMap<String, String>,
}

/// 解码后的消息内容枚举；JSON 为 `#[serde(tag = "contentType", rename_all = "snake_case")]`。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "Elem", tag = "contentType", rename_all = "snake_case")]
#[schemars(rename = "Elem")]
enum ElemWire {
    Text(TextElem),
    Image(ImageElem),
    Video(VideoElem),
    Audio(AudioElem),
    File(FileElem),
    Location(LocationElem),
    Card(CardElem),
    Sticker(StickerElem),
    Emoji(EmojiElem),
    Quote(QuoteElem),
    LinkCard(LinkCardElem),
    Forward(ForwardElem),
    Thread(ThreadElem),
    AppCard(AppCardElem),
    RichText(RichTextElem),
    ImageGroup(ImageGroupElem),
    System(SystemElem),
    Notification(NotificationElem),
    Custom(CustomElem),
    Placeholder(PlaceholderElem),
}

model_wire!(MentionElem, MentionElemWire);
model_wire!(MessagePreviewElem, MessagePreviewElemWire);
model_wire!(TextElem, TextElemWire);
model_wire!(EmojiElem, EmojiElemWire);
model_wire!(QuoteElem, QuoteElemWire);
model_wire!(ForwardItemElem, ForwardItemElemWire);
model_wire!(ForwardElem, ForwardElemWire);
model_wire!(ThreadElem, ThreadElemWire);
model_wire!(AppCardActionElem, AppCardActionElemWire);
model_wire!(AppCardElem, AppCardElemWire);
model_wire!(RichTextElem, RichTextElemWire);
model_wire!(ImageInfoElem, ImageInfoElemWire);
model_wire!(VideoInfoElem, VideoInfoElemWire);
model_wire!(AudioInfoElem, AudioInfoElemWire);
model_wire!(ImageElem, ImageElemWire);
model_wire!(VideoElem, VideoElemWire);
model_wire!(AudioElem, AudioElemWire);
model_wire!(FileElem, FileElemWire);
model_wire!(StickerElem, StickerElemWire);
model_wire!(ImageGroupElem, ImageGroupElemWire);
model_wire!(ImageGroupThumbnailElem, ImageGroupThumbnailElemWire);
model_wire!(LocationElem, LocationElemWire);
model_wire!(CardElem, CardElemWire);
model_wire!(LinkCardElem, LinkCardElemWire);
model_wire!(SystemElem, SystemElemWire);
model_wire!(NotificationElem, NotificationElemWire);
model_wire!(CustomElem, CustomElemWire);
model_wire!(PlaceholderElem, PlaceholderElemWire);
model_wire!(Elem, ElemWire);

#[derive(Serialize)]
#[serde(remote = "InlineMark", tag = "type", rename_all = "snake_case")]
enum InlineMarkWire {
    Bold,
    Italic,
    Strike,
}

#[derive(Serialize)]
#[serde(remote = "InlineNode", tag = "type", rename_all = "snake_case")]
enum InlineNodeWire {
    Text {
        text: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        marks: Vec<InlineMark>,
    },
    InlineCode {
        text: String,
    },
    HardBreak,
    Link {
        href: String,
        title: String,
        children: Vec<InlineNode>,
    },
}

impl Serialize for InlineMark {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        InlineMarkWire::serialize(self, serializer)
    }
}

impl Serialize for InlineNode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        InlineNodeWire::serialize(self, serializer)
    }
}
