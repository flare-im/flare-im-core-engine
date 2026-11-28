use super::decode::{
    APP_CARD_ANNOUNCEMENT, APP_CARD_MINI_PROGRAM, APP_CARD_SCHEDULE, APP_CARD_TASK, APP_CARD_VOTE,
    app_card_content, elem_ms_to_i64, proto_content_to_out, set_app_card_json_payload,
};
use super::plugin::{
    MAX_PLUGIN_CARD_ENVELOPE_BYTES, PLUGIN_MESSAGE_CARD_TYPE, plugin_card_envelope,
};
use super::{AudioInfoElem, CustomElem, Elem, ImageInfoElem, MentionElem, VideoInfoElem};
use flare_proto::common::message_content::Content as ProtoContent;
use serde_json::{Value, json};

fn mention_in(m: &MentionElem) -> flare_proto::common::Mention {
    flare_proto::common::Mention {
        r#type: m.r#type,
        user_id: m.user_id.clone(),
        user_ids: m.user_ids.clone(),
        role_id: m.role_id.clone(),
        start: m.start,
        length: m.length,
    }
}

pub(super) fn image_info_in(e: &ImageInfoElem) -> flare_proto::common::ImageInfo {
    flare_proto::common::ImageInfo {
        uuid: e.uuid.clone(),
        image_id: e.image_id.clone(),
        url: e.url.clone(),
        mime_type: e.mime_type.clone(),
        size: e.size,
        width: e.width,
        height: e.height,
        format: e.format,
        animated: e.animated,
        blurhash: e.blurhash.clone(),
    }
}

fn video_info_in(v: &VideoInfoElem) -> flare_proto::common::VideoInfo {
    flare_proto::common::VideoInfo {
        uuid: v.uuid.clone(),
        url: v.url.clone(),
        mime_type: v.mime_type.clone(),
        size: v.size,
        duration_ms: v.duration_ms,
        width: v.width,
        height: v.height,
    }
}

fn audio_info_in(a: &AudioInfoElem) -> flare_proto::common::AudioInfo {
    flare_proto::common::AudioInfo {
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
        Elem::Text(t) => ProtoContent::Text(flare_proto::common::TextContent {
            text: t.text.clone(),
            mentions: t.mentions.iter().map(mention_in).collect(),
        }),
        Elem::Image(i) => ProtoContent::Image(flare_proto::common::ImageContent {
            source: i.source.as_ref().map(image_info_in),
            thumbnail: i.thumbnail.as_ref().map(image_info_in),
            description: i.description.clone(),
            duration_ms: i.duration_ms,
        }),
        Elem::Video(v) => ProtoContent::Video(flare_proto::common::VideoContent {
            video_id: v.video_id.clone(),
            source: v.source.as_ref().map(video_info_in),
            cover: v.cover.as_ref().map(image_info_in),
            description: v.description.clone(),
        }),
        Elem::Audio(a) => ProtoContent::Audio(flare_proto::common::AudioContent {
            audio_id: a.audio_id.clone(),
            source: a.source.as_ref().map(audio_info_in),
            description: a.description.clone(),
        }),
        Elem::File(f) => ProtoContent::File(flare_proto::common::FileContent {
            file_id: f.file_id.clone(),
            file_name: f.file_name.clone(),
            mime_type: f.mime_type.clone(),
            file_size: f.file_size,
            url: f.url.clone(),
            description: f.description.clone(),
        }),
        Elem::Location(l) => ProtoContent::Location(flare_proto::common::LocationContent {
            longitude: l.longitude,
            latitude: l.latitude,
            address: l.address.clone(),
            title: l.title.clone(),
            zoom: l.zoom.map(i32::from),
            snapshot_url: l.snapshot_url.clone(),
            snapshot_local_path: l.snapshot_local_path.clone(),
        }),
        Elem::Card(card) => ProtoContent::Card(flare_proto::common::CardContent {
            card_type: card.card_type.clone(),
            id: card.id.clone(),
            title: card.title.clone(),
            subtitle: card.subtitle.clone(),
            avatar: card.avatar.clone(),
            attributes: card.extra.clone(),
        }),
        Elem::Sticker(s) => ProtoContent::Sticker(flare_proto::common::StickerContent {
            sticker_id: s.sticker_id.clone(),
            url: s.url.clone(),
            width: s.width,
            height: s.height,
            attributes: s.extra.clone(),
            package_id: s.package_id.clone(),
            format: s.format.clone(),
        }),
        Elem::Emoji(e) => ProtoContent::Emoji(flare_proto::common::EmojiContent {
            emoji: e.emoji.clone(),
            description: e.description.clone(),
            attributes: e.extra.clone(),
        }),
        Elem::Quote(q) => ProtoContent::Quote(Box::new(flare_proto::common::QuoteContent {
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
        })),
        Elem::LinkCard(l) => ProtoContent::LinkCard(flare_proto::common::LinkCardContent {
            url: l.url.clone(),
            title: l.title.clone(),
            description: l.description.clone(),
            thumbnail_url: l.thumbnail_url.clone(),
            site_name: l.site_name.clone(),
        }),
        Elem::Forward(f) => ProtoContent::Forward(flare_proto::common::ForwardContent {
            mode: f.mode,
            title: f.title.clone(),
            items: f
                .items
                .iter()
                .map(|it| flare_proto::common::ForwardItem {
                    source_message_id: it.source_message_id.clone(),
                    source_conversation_id: it.source_conversation_id.clone(),
                    source_sender_id: it.source_sender_id.clone(),
                    source_sender_name: it.source_sender_name.clone(),
                    source_message_created_at: it.source_message_time_ms.map(elem_ms_to_i64),
                    message_type: it.message_type,
                    plain_text: it.plain_text.clone(),
                    content: it.content.as_ref().map(|e| elem_to_message_content(e)),
                })
                .collect(),
        }),
        Elem::Thread(te) => ProtoContent::Thread(Box::new(flare_proto::common::ThreadContent {
            thread_id: te.thread_id.clone(),
            thread_title: te.thread_title.clone(),
            root_content: te
                .root_content
                .as_ref()
                .map(|b| Box::new(elem_to_message_content(b))),
            attributes: te.metadata.clone(),
        })),
        Elem::MiniProgram(m) => {
            let mut card =
                app_card_content(m.app_id.clone(), APP_CARD_MINI_PROGRAM, m.title.clone());
            card.thumbnail_url = m.thumbnail_url.clone();
            card.attributes = m.extra.clone();
            set_app_card_json_payload(&mut card, json!({ "page_path": m.page_path.clone() }));
            ProtoContent::AppCard(card)
        }
        Elem::RichText(r) => ProtoContent::RichText(flare_proto::common::RichTextContent {
            doc_json: r.doc_json.clone(),
            content_schema: r.content_schema.clone(),
            plain_text: r.plain_text.clone(),
            input_format: r.input_format.clone(),
            source_attributes: r.source_payload.clone(),
            input_format_version: r.input_format_version,
            title: r.title.clone(),
            search_text: r.search_text.clone(),
            render_hints_json: r.render_hints_json.clone(),
        }),
        Elem::ImageGroup(ig) => ProtoContent::ImageGroup(flare_proto::common::ImageGroupContent {
            images: ig.images.iter().map(image_info_in).collect(),
            description: ig.description.clone(),
            attributes: ig.metadata.clone(),
        }),
        Elem::System(s) => ProtoContent::System(flare_proto::common::SystemContent {
            event_kind: s.event_kind.clone(),
            body: s.body.clone(),
            attributes: s.data.clone(),
            payload: s.payload.clone(),
        }),
        Elem::Notification(n) => {
            ProtoContent::Notification(flare_proto::common::NotificationContent {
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
            })
        }
        Elem::Vote(v) => {
            let mut card = app_card_content(String::new(), APP_CARD_VOTE, v.title.clone());
            card.summary = v.options.join(", ");
            card.attributes = v.metadata.clone();
            set_app_card_json_payload(
                &mut card,
                json!({
                    "vote_id": v.vote_id.clone(),
                    "options": v.options.clone(),
                    "participant_user_ids": v.participant_user_ids.clone(),
                }),
            );
            ProtoContent::AppCard(card)
        }
        Elem::Task(t) => {
            let mut card = app_card_content(String::new(), APP_CARD_TASK, t.title.clone());
            card.attributes = t.metadata.clone();
            set_app_card_json_payload(
                &mut card,
                json!({
                    "task_id": t.task_id.clone(),
                    "status": t.status.clone(),
                    "participant_user_ids": t.participant_user_ids.clone(),
                }),
            );
            ProtoContent::AppCard(card)
        }
        Elem::Schedule(s) => {
            let mut card = app_card_content(String::new(), APP_CARD_SCHEDULE, s.title.clone());
            card.attributes = s.metadata.clone();
            set_app_card_json_payload(
                &mut card,
                json!({
                    "schedule_id": s.schedule_id.clone(),
                    "start_time_ms": s.start_time,
                    "end_time_ms": s.end_time,
                    "participant_user_ids": s.participant_user_ids.clone(),
                }),
            );
            ProtoContent::AppCard(card)
        }
        Elem::Announcement(a) => {
            let mut card = app_card_content(String::new(), APP_CARD_ANNOUNCEMENT, a.title.clone());
            card.summary = a.body.clone();
            card.attributes = a.metadata.clone();
            set_app_card_json_payload(&mut card, json!({ "pinned": a.pinned }));
            ProtoContent::AppCard(card)
        }
        // APP_CARD is projected as a CustomElem for renderer composition. JSON
        // bindings omit encoded_content; restore this generic envelope before
        // sending/forwarding so message_type and wire oneof remain consistent.
        Elem::Custom(c)
            if c.r#type == PLUGIN_MESSAGE_CARD_TYPE
                && c.payload.len() <= MAX_PLUGIN_CARD_ENVELOPE_BYTES =>
        {
            if let Some(envelope) = plugin_card_envelope(&c.payload) {
                let mut card = app_card_content(envelope.plugin_id, PLUGIN_MESSAGE_CARD_TYPE, "");
                card.summary = envelope.summary;
                card.payload_schema = "flare.plugin.message/v1".into();
                card.payload = c.payload.clone();
                card.attributes = c.metadata.clone();
                ProtoContent::AppCard(card)
            } else {
                ProtoContent::Custom(flare_proto::common::CustomContent {
                    r#type: c.r#type.clone(),
                    payload: c.payload.clone(),
                    description: c.description.clone(),
                    attributes: c.metadata.clone(),
                })
            }
        }
        Elem::Custom(c) => ProtoContent::Custom(flare_proto::common::CustomContent {
            r#type: c.r#type.clone(),
            payload: c.payload.clone(),
            description: c.description.clone(),
            attributes: c.metadata.clone(),
        }),
        Elem::Placeholder(p) => {
            ProtoContent::Placeholder(flare_proto::common::PlaceholderContent {
                reason: p.reason.clone(),
                payload: p.payload.clone(),
                fallback_text: p.fallback_text.clone(),
                attributes: p.metadata.clone(),
            })
        }
    }
}

/// 将展示用 `Elem` 编码为协议层 `MessageContent`。
///
/// 用于 `IMMessage.encoded_content` 为空但仍有解码后 `content` 的场景（例如 Tauri：`content_bytes` 对 JSON `skip`，`sdk_send` 仅回传 `content`）。
pub fn elem_to_message_content(elem: &Elem) -> flare_proto::common::MessageContent {
    flare_proto::common::MessageContent {
        content: Some(elem_to_proto_content(elem)),
    }
}
