use crate::domain::content::model::message_elem::{
    AudioInfoElem, ImageInfoElem, PLUGIN_MESSAGE_CARD_TYPE, VideoInfoElem, elem_plain_text,
};
use crate::domain::{Elem, MessageSearchKind};
use flare_im_core_protocol::common::MessageType;

fn push_search_part(out: &mut String, value: &str) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str(value);
}

fn push_image_info_search_text(out: &mut String, info: &ImageInfoElem) {
    push_search_part(out, &info.uuid);
    push_search_part(out, &info.mime_type);
}

fn push_video_info_search_text(out: &mut String, info: &VideoInfoElem) {
    push_search_part(out, &info.uuid);
    push_search_part(out, &info.mime_type);
}

fn push_audio_info_search_text(out: &mut String, info: &AudioInfoElem) {
    push_search_part(out, &info.uuid);
    push_search_part(out, &info.mime_type);
}

pub fn elem_search_text(elem: &Elem) -> Option<String> {
    let mut out = String::new();
    match elem {
        Elem::Text(text) => {
            push_search_part(&mut out, &text.text);
        }
        Elem::RichText(rich) => push_rich_text_search_text(&mut out, rich),
        Elem::Image(image) => push_image_search_text(&mut out, image),
        Elem::Video(video) => push_video_search_text(&mut out, video),
        Elem::Audio(audio) => {
            push_search_part(&mut out, &audio.description);
            push_search_part(&mut out, &audio.audio_id);
            if let Some(source) = &audio.source {
                push_audio_info_search_text(&mut out, source);
            }
        }
        Elem::File(file) => {
            push_search_part(&mut out, &file.file_name);
            push_search_part(&mut out, &file.description);
            push_search_part(&mut out, &file.mime_type);
            push_search_part(&mut out, &file.file_id);
        }
        Elem::Location(location) => {
            push_search_part(&mut out, &location.title);
            push_search_part(&mut out, &location.address);
        }
        Elem::Card(card) => {
            push_search_part(&mut out, &card.title);
            push_search_part(&mut out, &card.subtitle);
        }
        Elem::Emoji(emoji) => {
            push_search_part(&mut out, &emoji.emoji);
            push_search_part(&mut out, &emoji.description);
        }
        Elem::Quote(quote) => push_quote_search_text(&mut out, quote),
        Elem::LinkCard(link) => {
            push_search_part(&mut out, &link.title);
            push_search_part(&mut out, &link.description);
            push_search_part(&mut out, &link.site_name);
            push_search_part(&mut out, &link.url);
        }
        Elem::Forward(forward) => push_forward_search_text(&mut out, forward),
        Elem::Thread(thread) => push_thread_search_text(&mut out, thread),
        Elem::AppCard(card) => {
            push_search_part(&mut out, &card.title);
            push_search_part(&mut out, &card.subtitle);
            push_search_part(&mut out, &card.summary);
        }
        Elem::ImageGroup(group) => {
            push_search_part(&mut out, &group.description);
            for image in &group.images {
                push_image_info_search_text(&mut out, image);
            }
        }
        Elem::System(system) => {
            push_search_part(&mut out, &system.body);
            push_search_part(&mut out, &system.event_kind);
        }
        Elem::Notification(notification) => {
            push_search_part(&mut out, &notification.title);
            push_search_part(&mut out, &notification.body);
            push_search_part(&mut out, &notification.notification_type);
        }
        Elem::Custom(custom) => {
            push_search_part(&mut out, &custom.r#type);
            push_search_part(&mut out, &custom.description);
            // 平台代发的卡片可以没有外层描述。沿用预览对信封的校验，只索引公开文字。
            if custom.r#type == PLUGIN_MESSAGE_CARD_TYPE {
                let preview = elem_plain_text(elem);
                if preview != custom.description.trim() {
                    push_search_part(&mut out, &preview);
                }
            }
        }
        Elem::Placeholder(placeholder) => {
            push_search_part(&mut out, &placeholder.fallback_text);
            push_search_part(&mut out, &placeholder.reason);
        }
        Elem::Sticker(sticker) => {
            push_search_part(&mut out, &sticker.sticker_id);
            push_search_part(&mut out, &sticker.package_id);
            push_search_part(&mut out, &sticker.format);
        }
    }
    (!out.is_empty()).then_some(out)
}

pub fn message_types_for_search(kinds: &[MessageSearchKind]) -> Vec<MessageType> {
    let mut values = Vec::new();
    for kind in kinds {
        match kind {
            MessageSearchKind::Message => return Vec::new(),
            MessageSearchKind::Text => {
                values.push(MessageType::Text);
                values.push(MessageType::RichText);
                values.push(MessageType::Quote);
            }
            MessageSearchKind::Media => {
                values.push(MessageType::Image);
                values.push(MessageType::Video);
                values.push(MessageType::Audio);
                values.push(MessageType::File);
                values.push(MessageType::ImageGroup);
            }
            MessageSearchKind::Image => {
                values.push(MessageType::Image);
                values.push(MessageType::ImageGroup);
            }
            MessageSearchKind::Video => values.push(MessageType::Video),
            MessageSearchKind::Audio => values.push(MessageType::Audio),
            MessageSearchKind::File => values.push(MessageType::File),
        }
    }
    values.sort_unstable();
    values.dedup();
    values
}

fn push_rich_text_search_text(
    out: &mut String,
    rich: &crate::domain::content::model::message_elem::RichTextElem,
) {
    if let Some(title) = &rich.title {
        push_search_part(out, title);
    }
    push_search_part(out, &rich.plain_text);
    if let Some(search_text) = &rich.search_text {
        push_search_part(out, search_text);
    }
}

fn push_quote_search_text(
    out: &mut String,
    quote: &crate::domain::content::model::message_elem::QuoteElem,
) {
    push_search_part(out, &quote.quoted_text_preview);
    if let Some(current) = &quote.current_content
        && let Some(text) = elem_search_text(current)
    {
        push_search_part(out, &text);
    }
    if let Some(quoted) = &quote.quoted_content
        && let Some(text) = elem_search_text(quoted)
    {
        push_search_part(out, &text);
    }
}

fn push_forward_search_text(
    out: &mut String,
    forward: &crate::domain::content::model::message_elem::ForwardElem,
) {
    if let Some(title) = &forward.title {
        push_search_part(out, title);
    }
    for item in &forward.items {
        push_search_part(out, &item.plain_text);
        if let Some(content) = &item.content
            && let Some(text) = elem_search_text(content)
        {
            push_search_part(out, &text);
        }
    }
}

fn push_thread_search_text(
    out: &mut String,
    thread: &crate::domain::content::model::message_elem::ThreadElem,
) {
    push_search_part(out, &thread.thread_title);
    if let Some(root) = &thread.root_content
        && let Some(text) = elem_search_text(root)
    {
        push_search_part(out, &text);
    }
}

fn push_image_search_text(
    out: &mut String,
    image: &crate::domain::content::model::message_elem::ImageElem,
) {
    push_search_part(out, &image.description);
    if let Some(source) = &image.source {
        push_image_info_search_text(out, source);
    }
    if let Some(thumbnail) = &image.thumbnail {
        push_image_info_search_text(out, thumbnail);
    }
}

fn push_video_search_text(
    out: &mut String,
    video: &crate::domain::content::model::message_elem::VideoElem,
) {
    push_search_part(out, &video.description);
    push_search_part(out, &video.video_id);
    if let Some(source) = &video.source {
        push_video_info_search_text(out, source);
    }
    if let Some(cover) = &video.cover {
        push_image_info_search_text(out, cover);
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/policy/search_projection/tests.rs"]
mod tests;
