use super::decode::{app_card_content, elem_ms_to_i64, proto_content_to_out};
use crate::domain::content::model::message_elem::{
    AudioInfoElem, CustomElem, Elem, ImageInfoElem, MentionElem, VideoInfoElem,
};
use crate::domain::content::model::message_elem::{
    MAX_PLUGIN_CARD_ENVELOPE_BYTES, PLUGIN_MESSAGE_CARD_TYPE, plugin_card_envelope,
};
use flare_im_core_protocol_grpc_types::common::message_content::Content as ProtoContent;
use serde_json::Value;

fn mention_in(m: &MentionElem) -> flare_im_core_protocol_grpc_types::common::Mention {
    flare_im_core_protocol_grpc_types::common::Mention {
        r#type: m.r#type.into(),
        user_id: m.user_id.clone(),
        user_ids: m.user_ids.clone(),
        role_id: m.role_id.clone(),
        start: m.start,
        length: m.length,
    }
}

pub(super) fn image_info_in(
    info: &ImageInfoElem,
) -> flare_im_core_protocol_grpc_types::common::ImageInfo {
    image_info_into_wire(info.clone())
}

pub(super) fn image_info_into_wire(
    info: ImageInfoElem,
) -> flare_im_core_protocol_grpc_types::common::ImageInfo {
    flare_im_core_protocol_grpc_types::common::ImageInfo {
        uuid: info.uuid,
        image_id: info.image_id,
        url: info.url,
        mime_type: info.mime_type,
        size: info.size,
        width: info.width,
        height: info.height,
        format: info.format.into(),
        animated: info.animated,
        blurhash: info.blurhash,
    }
}

fn video_info_in(v: &VideoInfoElem) -> flare_im_core_protocol_grpc_types::common::VideoInfo {
    flare_im_core_protocol_grpc_types::common::VideoInfo {
        uuid: v.uuid.clone(),
        url: v.url.clone(),
        mime_type: v.mime_type.clone(),
        size: v.size,
        duration_ms: v.duration_ms,
        width: v.width,
        height: v.height,
    }
}

fn audio_info_in(a: &AudioInfoElem) -> flare_im_core_protocol_grpc_types::common::AudioInfo {
    flare_im_core_protocol_grpc_types::common::AudioInfo {
        uuid: a.uuid.clone(),
        url: a.url.clone(),
        mime_type: a.mime_type.clone(),
        size: a.size,
        duration_ms: a.duration_ms,
    }
}

/// `Elem` → `message_content.proto` 的 `Content` oneof（与 [proto_content_to_out] 互逆）。
fn elem_to_proto_content(elem: &Elem) -> ProtoContent {
    match elem {
        Elem::Text(t) => {
            ProtoContent::Text(flare_im_core_protocol_grpc_types::common::TextContent {
                text: t.text.clone(),
                mentions: t.mentions.iter().map(mention_in).collect(),
            })
        }
        Elem::Image(i) => {
            ProtoContent::Image(flare_im_core_protocol_grpc_types::common::ImageContent {
                source: i.source.as_ref().map(image_info_in),
                thumbnail: i.thumbnail.as_ref().map(image_info_in),
                description: i.description.clone(),
                duration_ms: i.duration_ms,
            })
        }
        Elem::Video(v) => {
            ProtoContent::Video(flare_im_core_protocol_grpc_types::common::VideoContent {
                video_id: v.video_id.clone(),
                source: v.source.as_ref().map(video_info_in),
                cover: v.cover.as_ref().map(image_info_in),
                description: v.description.clone(),
            })
        }
        Elem::Audio(a) => {
            ProtoContent::Audio(flare_im_core_protocol_grpc_types::common::AudioContent {
                audio_id: a.audio_id.clone(),
                source: a.source.as_ref().map(audio_info_in),
                description: a.description.clone(),
            })
        }
        Elem::File(f) => {
            ProtoContent::File(flare_im_core_protocol_grpc_types::common::FileContent {
                file_id: f.file_id.clone(),
                file_name: f.file_name.clone(),
                mime_type: f.mime_type.clone(),
                file_size: f.file_size,
                url: f.url.clone(),
                description: f.description.clone(),
            })
        }
        Elem::Location(l) => {
            ProtoContent::Location(flare_im_core_protocol_grpc_types::common::LocationContent {
                longitude: l.longitude,
                latitude: l.latitude,
                address: l.address.clone(),
                title: l.title.clone(),
                zoom: l.zoom.map(i32::from),
                snapshot_url: l.snapshot_url.clone(),
                snapshot_local_path: l.snapshot_local_path.clone(),
            })
        }
        Elem::Card(card) => {
            ProtoContent::Card(flare_im_core_protocol_grpc_types::common::CardContent {
                card_type: card.card_type.clone(),
                id: card.id.clone(),
                title: card.title.clone(),
                subtitle: card.subtitle.clone(),
                avatar: card.avatar.clone(),
                attributes: card.extra.clone(),
            })
        }
        Elem::Sticker(s) => {
            ProtoContent::Sticker(flare_im_core_protocol_grpc_types::common::StickerContent {
                sticker_id: s.sticker_id.clone(),
                url: s.url.clone(),
                width: s.width,
                height: s.height,
                attributes: s.extra.clone(),
                package_id: s.package_id.clone(),
                format: s.format.clone(),
            })
        }
        Elem::Emoji(e) => {
            ProtoContent::Emoji(flare_im_core_protocol_grpc_types::common::EmojiContent {
                emoji: e.emoji.clone(),
                description: e.description.clone(),
                attributes: e.extra.clone(),
            })
        }
        Elem::Quote(q) => ProtoContent::from(q),
        Elem::LinkCard(l) => {
            ProtoContent::LinkCard(flare_im_core_protocol_grpc_types::common::LinkCardContent {
                url: l.url.clone(),
                title: l.title.clone(),
                description: l.description.clone(),
                thumbnail_url: l.thumbnail_url.clone(),
                site_name: l.site_name.clone(),
            })
        }
        Elem::Forward(f) => ProtoContent::from(f),
        Elem::Thread(te) => ProtoContent::from(te),
        Elem::RichText(r) => ProtoContent::from(r),
        Elem::ImageGroup(ig) => ProtoContent::from(ig),
        Elem::System(s) => {
            ProtoContent::System(flare_im_core_protocol_grpc_types::common::SystemContent {
                event_kind: s.event_kind.clone(),
                body: s.body.clone(),
                attributes: s.data.clone(),
                payload: s.payload.clone(),
            })
        }
        Elem::Notification(n) => ProtoContent::from(n),
        Elem::AppCard(card) => {
            ProtoContent::AppCard(flare_im_core_protocol_grpc_types::common::AppCardContent {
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
                    .map(
                        |action| flare_im_core_protocol_grpc_types::common::AppCardAction {
                            id: action.id.clone(),
                            label: action.label.clone(),
                            action_type: action.action_type.clone(),
                            target: action.target.clone(),
                            attributes: action.attributes.clone(),
                        },
                    )
                    .collect(),
                attributes: card.attributes.clone(),
            })
        }
        Elem::Custom(custom) => encode_custom(custom),
        Elem::Placeholder(p) => ProtoContent::Placeholder(
            flare_im_core_protocol_grpc_types::common::PlaceholderContent {
                reason: p.reason.clone(),
                payload: p.payload.clone(),
                fallback_text: p.fallback_text.clone(),
                attributes: p.metadata.clone(),
            },
        ),
    }
}

// JSON bindings omit encoded_content. Rebuild the generic card envelope when
// the CustomElem represents a plugin card so the wire oneof stays consistent.
fn encode_custom(custom: &CustomElem) -> ProtoContent {
    if custom.r#type == PLUGIN_MESSAGE_CARD_TYPE
        && custom.payload.len() <= MAX_PLUGIN_CARD_ENVELOPE_BYTES
        && let Some(envelope) = plugin_card_envelope(&custom.payload)
    {
        let mut card = app_card_content(envelope.plugin_id, PLUGIN_MESSAGE_CARD_TYPE, "");
        card.summary = envelope.summary;
        card.payload_schema = "flare.plugin.message/v1".into();
        card.payload = custom.payload.clone();
        card.attributes = custom.metadata.clone();
        return ProtoContent::AppCard(card);
    }
    ProtoContent::Custom(flare_im_core_protocol_grpc_types::common::CustomContent {
        r#type: custom.r#type.clone(),
        payload: custom.payload.clone(),
        description: custom.description.clone(),
        attributes: custom.metadata.clone(),
    })
}

impl From<&crate::domain::content::model::message_elem::QuoteElem> for ProtoContent {
    fn from(q: &crate::domain::content::model::message_elem::QuoteElem) -> Self {
        ProtoContent::Quote(Box::new(
            flare_im_core_protocol_grpc_types::common::QuoteContent {
                quoted_message_id: q.quoted_message_id.clone(),
                quoted_sender_id: q.quoted_sender_id.clone(),
                quoted_text_preview: q.quoted_text_preview.clone(),
                quoted_content: q
                    .quoted_content
                    .as_ref()
                    .map(|b| Box::new(elem_to_message_content(b))),
                current_content: q
                    .current_content
                    .as_ref()
                    .map(|b| Box::new(elem_to_message_content(b))),
            },
        ))
    }
}

impl From<&crate::domain::content::model::message_elem::ForwardElem> for ProtoContent {
    fn from(f: &crate::domain::content::model::message_elem::ForwardElem) -> Self {
        ProtoContent::Forward(flare_im_core_protocol_grpc_types::common::ForwardContent {
            mode: f.mode.into(),
            title: f.title.clone(),
            items: f
                .items
                .iter()
                .map(
                    |it| flare_im_core_protocol_grpc_types::common::ForwardItem {
                        source_message_id: it.source_message_id.clone(),
                        source_conversation_id: it.source_conversation_id.clone(),
                        source_sender_id: it.source_sender_id.clone(),
                        source_sender_name: it.source_sender_name.clone(),
                        source_message_created_at: it.source_message_time_ms.map(elem_ms_to_i64),
                        message_type: it.message_type.into(),
                        plain_text: it.plain_text.clone(),
                        content: it.content.as_ref().map(|e| elem_to_message_content(e)),
                    },
                )
                .collect(),
        })
    }
}

impl From<&crate::domain::content::model::message_elem::ThreadElem> for ProtoContent {
    fn from(te: &crate::domain::content::model::message_elem::ThreadElem) -> Self {
        ProtoContent::Thread(Box::new(
            flare_im_core_protocol_grpc_types::common::ThreadContent {
                thread_id: te.thread_id.clone(),
                thread_title: te.thread_title.clone(),
                root_content: te
                    .root_content
                    .as_ref()
                    .map(|b| Box::new(elem_to_message_content(b))),
                attributes: te.metadata.clone(),
            },
        ))
    }
}

impl From<&crate::domain::content::model::message_elem::RichTextElem> for ProtoContent {
    fn from(r: &crate::domain::content::model::message_elem::RichTextElem) -> Self {
        ProtoContent::RichText(flare_im_core_protocol_grpc_types::common::RichTextContent {
            doc_json: r.doc_json.clone(),
            content_schema: r.content_schema.clone(),
            plain_text: r.plain_text.clone(),
            input_format: r.input_format.clone(),
            source_attributes: r.source_payload.clone(),
            input_format_version: r.input_format_version,
            title: r.title.clone(),
            search_text: r.search_text.clone(),
            render_hints_json: r.render_hints_json.clone(),
        })
    }
}

impl From<&crate::domain::content::model::message_elem::ImageGroupElem> for ProtoContent {
    fn from(ig: &crate::domain::content::model::message_elem::ImageGroupElem) -> Self {
        ProtoContent::ImageGroup(
            flare_im_core_protocol_grpc_types::common::ImageGroupContent {
                images: ig.images.iter().map(image_info_in).collect(),
                description: ig.description.clone(),
                attributes: ig.metadata.clone(),
            },
        )
    }
}

impl From<&crate::domain::content::model::message_elem::NotificationElem> for ProtoContent {
    fn from(n: &crate::domain::content::model::message_elem::NotificationElem) -> Self {
        ProtoContent::Notification(
            flare_im_core_protocol_grpc_types::common::NotificationContent {
                title: n.title.clone(),
                body: n.body.clone(),
                notification_type: n.notification_type.clone(),
                attributes: n.data.clone(),
                target_user_ids: n.target_user_ids.clone(),
                target_role_id: n.target_role_id.clone(),
                notify_all: n.notify_all,
                persistent: n.persistent,
                show_in_list: n.show_in_list,
                show_badge: n.show_badge,
                play_sound: n.play_sound,
            },
        )
    }
}

/// 将展示用 `Elem` 编码为协议层 `MessageContent`。
///
/// 用于 `IMMessage.encoded_content` 为空但仍有解码后 `content` 的场景（例如 Tauri：`content_bytes` 对 JSON `skip`，`sdk_send` 仅回传 `content`）。
pub fn elem_to_message_content(
    elem: &Elem,
) -> flare_im_core_protocol_grpc_types::common::MessageContent {
    flare_im_core_protocol_grpc_types::common::MessageContent {
        content: Some(elem_to_proto_content(elem)),
    }
}
