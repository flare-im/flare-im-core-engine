use std::collections::HashMap;

use super::model::message_elem::ImageInfoElem;

use super::TextMentionPlan;
use super::model::draft::RawDraftContent;
use super::policy::message_builder::*;
use crate::domain::IMMessage;
use crate::error::Result;

pub(crate) type DraftBuilder = fn(DraftRequest<'_>) -> Result<IMMessage>;

pub(crate) enum DraftRequest<'a> {
    Text {
        conversation_id: &'a str,
        sender_id: &'a str,
        text: &'a str,
        mentions: TextMentionPlan,
    },
    Quote {
        conversation_id: &'a str,
        sender_id: &'a str,
        quoted_message_id: &'a str,
        text: &'a str,
        quoted_sender_id: Option<&'a str>,
        quoted_text_preview: Option<&'a str>,
        quoted_content: Option<RawDraftContent>,
    },
    ThreadReply {
        conversation_id: &'a str,
        sender_id: &'a str,
        thread_id: &'a str,
        text: &'a str,
    },
    Forward {
        conversation_id: &'a str,
        sender_id: &'a str,
        merge: bool,
        title: &'a str,
        sources: &'a [IMMessage],
    },
    Content {
        conversation_id: &'a str,
        sender_id: &'a str,
        content: RawDraftContent,
    },
    Image {
        conversation_id: &'a str,
        sender_id: &'a str,
        image_id: &'a str,
        description: &'a str,
    },
    ImageWithThumbnail {
        conversation_id: &'a str,
        sender_id: &'a str,
        source_image_id: &'a str,
        thumbnail_image_id: &'a str,
    },
    ImageGroup {
        conversation_id: &'a str,
        sender_id: &'a str,
        images: Vec<ImageInfoElem>,
        description: String,
        metadata: HashMap<String, String>,
    },
    Video {
        conversation_id: &'a str,
        sender_id: &'a str,
        video_id: &'a str,
        description: &'a str,
    },
    Audio {
        conversation_id: &'a str,
        sender_id: &'a str,
        audio_id: &'a str,
    },
    File {
        conversation_id: &'a str,
        sender_id: &'a str,
        file_id: &'a str,
    },
    Location(BuildLocationRequest),
    Card(BuildCardRequest),
    Sticker(BuildStickerRequest),
    Emoji {
        conversation_id: &'a str,
        sender_id: &'a str,
        emoji: &'a str,
    },
    LinkCard(BuildLinkCardRequest),
    RichDoc(BuildRichDocRequest),
    System {
        conversation_id: &'a str,
        sender_id: &'a str,
        event_kind: &'a str,
        body: &'a str,
    },
    Notification {
        conversation_id: &'a str,
        sender_id: &'a str,
        title: &'a str,
        body: &'a str,
    },
    Custom {
        conversation_id: &'a str,
        sender_id: &'a str,
        kind: &'a str,
    },
    Placeholder {
        conversation_id: &'a str,
        sender_id: &'a str,
        reason: &'a str,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct ContentEncoder {
    pub text: fn(&str) -> Vec<u8>,
    pub rich_doc: fn(super::model::draft::RichDocInput) -> Result<Vec<u8>>,
}
