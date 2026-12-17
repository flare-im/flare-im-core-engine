use super::super::message::decode_message_enum;
use crate::domain::content::model::decoded::DecodedContent;
use crate::domain::content::model::message_elem::{
    AppCardActionElem, AppCardElem, AudioElem, AudioInfoElem, CardElem, CustomElem, Elem,
    EmojiElem, FileElem, ForwardElem, ForwardItemElem, ImageElem, ImageGroupElem,
    ImageGroupThumbnailElem, ImageInfoElem, LinkCardElem, LocationElem, MentionElem,
    NotificationElem, PLUGIN_MESSAGE_CARD_TYPE, PlaceholderElem, QuoteElem, RichTextElem,
    StickerElem, SystemElem, TextElem, ThreadElem, UNSUPPORTED_CONTENT_REASON, VideoElem,
    VideoInfoElem,
};
use crate::error::{CoreSdkError, Result};
use flare_im_core_protocol::common::{ImageFormat, message_content::Content as ProtoContent};
use serde_json::Value;

/// 解码前 proto `ImageContent` 是否视为动图（与 [crate::content::message_elem::image_elem_is_motion] 语义一致）
pub fn proto_image_content_is_motion(i: &flare_im_core_protocol::common::ImageContent) -> bool {
    i.source.as_ref().is_some_and(|s| {
        if s.animated {
            return true;
        }
        if s.format == ImageFormat::Gif as i32 || s.format == ImageFormat::Apng as i32 {
            return true;
        }
        let m = s.mime_type.to_lowercase();
        m.contains("gif") || m.contains("apng")
    })
}

#[inline]
fn proto_ms_to_u64(ms: i64) -> u64 {
    if ms > 0 { ms as u64 } else { 0 }
}

#[inline]
pub(super) fn elem_ms_to_i64(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn app_card_to_elem(card: &flare_im_core_protocol::common::AppCardContent) -> Elem {
    match card.card_type.as_str() {
        PLUGIN_MESSAGE_CARD_TYPE => Elem::Custom(CustomElem {
            r#type: card.card_type.clone(),
            payload: card.payload.clone(),
            description: if card.summary.is_empty() {
                card.title.clone()
            } else {
                card.summary.clone()
            },
            metadata: card.attributes.clone(),
        }),
        _ => Elem::AppCard(AppCardElem::from(card)),
    }
}

impl From<&flare_im_core_protocol::common::AppCardContent> for AppCardElem {
    fn from(card: &flare_im_core_protocol::common::AppCardContent) -> Self {
        Self {
            app_id: card.app_id.clone(),
            card_type: card.card_type.clone(),
            title: card.title.clone(),
            subtitle: card.subtitle.clone(),
            summary: card.summary.clone(),
            thumbnail_url: card.thumbnail_url.clone(),
            payload_schema: card.payload_schema.clone(),
            payload: card.payload.clone(),
            actions: card
                .actions
                .iter()
                .map(|action| AppCardActionElem {
                    id: action.id.clone(),
                    label: action.label.clone(),
                    action_type: action.action_type.clone(),
                    target: action.target.clone(),
                    attributes: action.attributes.clone(),
                })
                .collect(),
            attributes: card.attributes.clone(),
        }
    }
}

pub(super) fn app_card_content(
    app_id: impl Into<String>,
    card_type: impl Into<String>,
    title: impl Into<String>,
) -> flare_im_core_protocol::common::AppCardContent {
    flare_im_core_protocol::common::AppCardContent {
        app_id: app_id.into(),
        card_type: card_type.into(),
        title: title.into(),
        subtitle: String::new(),
        summary: String::new(),
        thumbnail_url: String::new(),
        payload_schema: String::new(),
        payload: Vec::new(),
        actions: Vec::new(),
        attributes: std::collections::HashMap::new(),
    }
}

pub(super) fn image_info_out(
    info: Option<&flare_im_core_protocol::common::ImageInfo>,
) -> Result<Option<ImageInfoElem>> {
    info.cloned().map(image_info_from_wire).transpose()
}

pub(crate) fn image_info_from_wire(
    image: flare_im_core_protocol::common::ImageInfo,
) -> Result<ImageInfoElem> {
    Ok(ImageInfoElem {
        uuid: image.uuid,
        image_id: image.image_id,
        url: image.url,
        mime_type: image.mime_type,
        size: image.size,
        width: image.width,
        height: image.height,
        format: decode_message_enum("image.format", image.format)?,
        animated: image.animated,
        blurhash: image.blurhash,
        local_path: None,
        placeholder_data_url: None,
    })
}

fn video_info_out(o: Option<&flare_im_core_protocol::common::VideoInfo>) -> Option<VideoInfoElem> {
    let v = o?;
    Some(VideoInfoElem {
        uuid: v.uuid.clone(),
        url: v.url.clone(),
        mime_type: v.mime_type.clone(),
        size: v.size,
        duration_ms: v.duration_ms,
        width: v.width,
        height: v.height,
    })
}

fn audio_info_out(o: Option<&flare_im_core_protocol::common::AudioInfo>) -> Option<AudioInfoElem> {
    let a = o?;
    Some(AudioInfoElem {
        uuid: a.uuid.clone(),
        url: a.url.clone(),
        mime_type: a.mime_type.clone(),
        size: a.size,
        duration_ms: a.duration_ms,
    })
}

fn mention_out(m: &flare_im_core_protocol::common::Mention) -> Result<MentionElem> {
    Ok(MentionElem {
        r#type: decode_message_enum("mentions.type", m.r#type)?,
        user_id: m.user_id.clone(),
        user_ids: m.user_ids.clone(),
        role_id: m.role_id.clone(),
        start: m.start,
        length: m.length,
    })
}

fn nested_content(
    mc: Option<&flare_im_core_protocol::common::MessageContent>,
) -> Result<Option<Box<Elem>>> {
    mc.and_then(|message| message.content.as_ref())
        .map(|content| proto_content_to_out(content).map(Box::new))
        .transpose()
}

pub(super) fn proto_content_to_out(c: &ProtoContent) -> Result<Elem> {
    Ok(match c {
        ProtoContent::Text(t) => Elem::Text(TextElem {
            text: t.text.clone(),
            mentions: t.mentions.iter().map(mention_out).collect::<Result<_>>()?,
        }),
        ProtoContent::Image(i) => Elem::Image(ImageElem {
            source: image_info_out(i.source.as_ref())?,
            thumbnail: image_info_out(i.thumbnail.as_ref())?,
            description: i.description.clone(),
            duration_ms: i.duration_ms,
        }),
        ProtoContent::Video(v) => Elem::Video(VideoElem {
            video_id: v.video_id.clone(),
            source: video_info_out(v.source.as_ref()),
            cover: image_info_out(v.cover.as_ref())?,
            description: v.description.clone(),
            local_path: None,
        }),
        ProtoContent::Audio(a) => Elem::Audio(AudioElem {
            audio_id: a.audio_id.clone(),
            source: audio_info_out(a.source.as_ref()),
            description: a.description.clone(),
            local_path: None,
        }),
        ProtoContent::File(f) => Elem::File(FileElem {
            file_id: f.file_id.clone(),
            file_name: f.file_name.clone(),
            mime_type: f.mime_type.clone(),
            file_size: f.file_size,
            url: f.url.clone(),
            description: f.description.clone(),
            local_path: None,
        }),
        ProtoContent::Location(l) => Elem::Location(LocationElem {
            latitude: l.latitude,
            longitude: l.longitude,
            title: l.title.clone(),
            address: l.address.clone(),
            zoom: l.zoom.map(|z| z.clamp(0, 255) as u8),
            snapshot_url: l.snapshot_url.clone(),
            snapshot_local_path: l.snapshot_local_path.clone(),
        }),
        ProtoContent::Card(card) => Elem::Card(CardElem {
            card_type: card.card_type.clone(),
            id: card.id.clone(),
            title: card.title.clone(),
            subtitle: card.subtitle.clone(),
            avatar: card.avatar.clone(),
            extra: card.attributes.clone(),
        }),
        ProtoContent::Sticker(s) => Elem::Sticker(StickerElem {
            sticker_id: s.sticker_id.clone(),
            package_id: s.package_id.clone(),
            url: s.url.clone(),
            width: s.width,
            height: s.height,
            format: s.format.clone(),
            extra: s.attributes.clone(),
        }),
        ProtoContent::Emoji(e) => Elem::Emoji(EmojiElem {
            emoji: e.emoji.clone(),
            description: e.description.clone(),
            extra: e.attributes.clone(),
        }),
        ProtoContent::Quote(q) => Elem::try_from(q.as_ref())?,
        ProtoContent::LinkCard(l) => Elem::LinkCard(LinkCardElem {
            url: l.url.clone(),
            title: l.title.clone(),
            description: l.description.clone(),
            thumbnail_url: l.thumbnail_url.clone(),
            site_name: l.site_name.clone(),
        }),
        ProtoContent::Forward(f) => Elem::try_from(f)?,
        ProtoContent::Thread(t) => Elem::try_from(t.as_ref())?,
        ProtoContent::AppCard(a) => app_card_to_elem(a),
        ProtoContent::RichText(r) => Elem::from(r),
        ProtoContent::ImageGroup(ig) => Elem::try_from(ig)?,
        ProtoContent::System(s) => Elem::System(SystemElem {
            event_kind: s.event_kind.clone(),
            body: s.body.clone(),
            data: s.attributes.clone(),
            payload: s.payload.clone(),
        }),
        ProtoContent::Notification(n) => Elem::from(n),
        // A plugin card is only ever an APP_CARD (posted by the platform); its Custom
        // projection below is what renderers key on. A wire Custom of the same type is
        // nobody's card (Ingest never vetted it, Core binds no entity to it): unknown
        // content, so no host draws it as a card.
        ProtoContent::Custom(c) if c.r#type == PLUGIN_MESSAGE_CARD_TYPE => {
            Elem::Placeholder(PlaceholderElem {
                reason: UNSUPPORTED_CONTENT_REASON.to_string(),
                payload: Vec::new(),
                fallback_text: String::new(),
                metadata: std::collections::HashMap::new(),
            })
        }
        ProtoContent::Custom(c) => Elem::Custom(CustomElem {
            r#type: c.r#type.clone(),
            payload: c.payload.clone(),
            description: c.description.clone(),
            metadata: c.attributes.clone(),
        }),
        ProtoContent::Placeholder(p) => Elem::Placeholder(PlaceholderElem {
            reason: p.reason.clone(),
            payload: p.payload.clone(),
            fallback_text: p.fallback_text.clone(),
            metadata: p.attributes.clone(),
        }),
    })
}

impl TryFrom<&flare_im_core_protocol::common::QuoteContent> for Elem {
    type Error = CoreSdkError;

    fn try_from(q: &flare_im_core_protocol::common::QuoteContent) -> Result<Self> {
        Ok(Elem::Quote(QuoteElem {
            quoted_message_id: q.quoted_message_id.clone(),
            quoted_sender_id: q.quoted_sender_id.clone(),
            quoted_text_preview: q.quoted_text_preview.clone(),
            quoted_content: nested_content(q.quoted_content.as_deref())?,
            current_content: nested_content(q.current_content.as_deref())?,
        }))
    }
}

impl TryFrom<&flare_im_core_protocol::common::ForwardContent> for Elem {
    type Error = CoreSdkError;

    fn try_from(f: &flare_im_core_protocol::common::ForwardContent) -> Result<Self> {
        Ok(Elem::Forward(ForwardElem {
            mode: decode_message_enum("forward.mode", f.mode)?,
            title: f.title.clone(),
            items: f
                .items
                .iter()
                .map(|it| {
                    Ok(ForwardItemElem {
                        source_message_id: it.source_message_id.clone(),
                        source_conversation_id: it.source_conversation_id.clone(),
                        source_sender_id: it.source_sender_id.clone(),
                        source_sender_name: it.source_sender_name.clone(),
                        source_message_time_ms: {
                            it.source_message_created_at.and_then(|ms| {
                                let ms = proto_ms_to_u64(ms);
                                if ms == 0 { None } else { Some(ms) }
                            })
                        },
                        message_type: decode_message_enum(
                            "forward.items.messageType",
                            it.message_type,
                        )?,
                        plain_text: it.plain_text.clone(),
                        content: nested_content(it.content.as_ref())?,
                    })
                })
                .collect::<Result<_>>()?,
        }))
    }
}

impl TryFrom<&flare_im_core_protocol::common::ThreadContent> for Elem {
    type Error = CoreSdkError;

    fn try_from(t: &flare_im_core_protocol::common::ThreadContent) -> Result<Self> {
        Ok(Elem::Thread(ThreadElem {
            thread_id: t.thread_id.clone(),
            thread_title: t.thread_title.clone(),
            root_content: nested_content(t.root_content.as_deref())?,
            metadata: t.attributes.clone(),
        }))
    }
}

impl From<&flare_im_core_protocol::common::RichTextContent> for Elem {
    fn from(r: &flare_im_core_protocol::common::RichTextContent) -> Self {
        Elem::RichText(RichTextElem {
            doc_json: r.doc_json.clone(),
            content_schema: r.content_schema.clone(),
            plain_text: r.plain_text.clone(),
            input_format: r.input_format.clone(),
            input_format_version: r.input_format_version,
            source_payload: r.source_attributes.clone(),
            title: r.title.clone(),
            search_text: r.search_text.clone(),
            render_hints_json: r.render_hints_json.clone(),
        })
    }
}

impl TryFrom<&flare_im_core_protocol::common::ImageGroupContent> for Elem {
    type Error = CoreSdkError;

    fn try_from(ig: &flare_im_core_protocol::common::ImageGroupContent) -> Result<Self> {
        Ok(Elem::ImageGroup(ImageGroupElem {
            images: ig
                .images
                .iter()
                .cloned()
                .map(image_info_from_wire)
                .collect::<Result<_>>()?,
            thumbnails: if ig.has_valid_thumbnails() {
                ig.thumbnails
                    .iter()
                    .filter_map(|entry| {
                        let thumbnail = image_info_from_wire(entry.thumbnail.clone()?).ok()?;
                        Some(ImageGroupThumbnailElem {
                            image_index: entry.image_index,
                            thumbnail,
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            },
            description: ig.description.clone(),
            metadata: ig.attributes.clone(),
        }))
    }
}

impl From<&flare_im_core_protocol::common::NotificationContent> for Elem {
    fn from(n: &flare_im_core_protocol::common::NotificationContent) -> Self {
        Elem::Notification(NotificationElem {
            title: n.title.clone(),
            body: n.body.clone(),
            notification_type: n.notification_type.clone(),
            data: n.attributes.clone(),
            target_user_ids: n.target_user_ids.clone(),
            target_role_id: n.target_role_id.clone(),
            notify_all: n.notify_all,
            persistent: n.persistent,
            show_in_list: n.show_in_list,
            show_badge: n.show_badge,
            play_sound: n.play_sound,
        })
    }
}

/// Convert known content into an element and report invalid enumeration codes.
pub fn decoded_content_to_elem(decoded: &DecodedContent) -> Result<Option<Elem>> {
    decoded.as_content().map(proto_content_to_out).transpose()
}
