//! 消息 content 解码后的可序列化结构，供各接入层（Tauri / FFI / 其他）按消息类型获取对应结构数据。
//! 与 message_content.proto 的 Content oneof 一一对应；JSON 字段为 camelCase（如 `contentType`），接入层不再做命名转换。

mod text;
pub use text::*;
mod media;
pub use media::*;
mod cards;
pub use cards::*;
mod decode;
mod encode;
mod plugin;
mod preview;

pub use decode::{
    decoded_content_to_elem, image_elem_is_motion, image_info_elem_is_motion,
    proto_image_content_is_motion,
};
pub use encode::elem_to_message_content;
pub(crate) use plugin::{
    MAX_PLUGIN_CARD_ENVELOPE_BYTES, PLUGIN_MESSAGE_CARD_TYPE, UNSUPPORTED_CONTENT_REASON,
    plugin_card_envelope,
};
pub use preview::{elem_plain_summary, elem_plain_text, elem_preview_storage_payload};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------- 各 Content 类型的 Elem 结构 ----------

/// 解码后的消息内容枚举；JSON 为 `#[serde(tag = "contentType", rename_all = "snake_case")]`。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "contentType", rename_all = "snake_case")]
pub enum Elem {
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
    MiniProgram(MiniProgramElem),
    RichText(RichTextElem),
    ImageGroup(ImageGroupElem),
    System(SystemElem),
    Notification(NotificationElem),
    Vote(VoteElem),
    Task(TaskElem),
    Schedule(ScheduleElem),
    Announcement(AnnouncementElem),
    Custom(CustomElem),
    Placeholder(PlaceholderElem),
}

impl Elem {
    /// Reads message content from a JSON value, through [`crate::json`].
    ///
    /// The SDK's entry point for reading content on its own; content inside a message is read
    /// with the message ([`IMMessage::from_json_str`](crate::domain::IMMessage::from_json_str),
    /// [`IMMessage::from_json_value`](crate::domain::IMMessage::from_json_value)), which explains
    /// why these readers are compiled in this crate.
    pub fn from_json_value(value: Value) -> serde_json::Result<Self> {
        crate::domain::content::policy::json::from_value(value)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/domain/content/model/message_elem/mod/tests.rs"]
mod tests;
