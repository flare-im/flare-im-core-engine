use super::plugin::{PLUGIN_MESSAGE_CARD_TYPE, UNSUPPORTED_CONTENT_REASON};
use super::{
    AnnouncementElem, AudioElem, AudioInfoElem, CardElem, CustomElem, Elem, EmojiElem, FileElem,
    ForwardElem, ForwardItemElem, ImageElem, ImageGroupElem, ImageInfoElem, LinkCardElem,
    LocationElem, MentionElem, MiniProgramElem, NotificationElem, PlaceholderElem, QuoteElem,
    RichTextElem, ScheduleElem, StickerElem, SystemElem, TaskElem, TextElem, ThreadElem, VideoElem,
    VideoInfoElem, VoteElem,
};
use crate::domain::content::policy::decoder::DecodedContent;
use flare_proto::common::{ImageFormat, message_content::Content as ProtoContent};
use serde_json::{Map, Value};

pub(super) const APP_CARD_MINI_PROGRAM: &str = "mini_program";
pub(super) const APP_CARD_VOTE: &str = "vote";
pub(super) const APP_CARD_TASK: &str = "task";
pub(super) const APP_CARD_SCHEDULE: &str = "schedule";
pub(super) const APP_CARD_ANNOUNCEMENT: &str = "announcement";

/// 是否按「动图」展示（GIF/APNG/animated 标记等）
pub fn image_info_elem_is_motion(s: &ImageInfoElem) -> bool {
    if s.animated {
        return true;
    }
    if s.format == ImageFormat::Gif as i32 || s.format == ImageFormat::Apng as i32 {
        return true;
    }
    let m = s.mime_type.to_lowercase();
    m.contains("gif") || m.contains("apng")
}

/// `ImageContent` 层级：源图是否为动图类
pub fn image_elem_is_motion(i: &ImageElem) -> bool {
    i.source.as_ref().is_some_and(image_info_elem_is_motion)
}

/// 解码前 proto `ImageContent` 是否视为动图（与 [image_elem_is_motion] 语义一致）
pub fn proto_image_content_is_motion(i: &flare_proto::common::ImageContent) -> bool {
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

fn split_attr_list(value: Option<&String>) -> Vec<String> {
    value
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn app_card_payload(card: &flare_proto::common::AppCardContent) -> Map<String, Value> {
    serde_json::from_slice::<Value>(&card.payload)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn payload_string(payload: &Map<String, Value>, key: &str, fallback: Option<&String>) -> String {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .or_else(|| fallback.cloned())
        .unwrap_or_default()
}

fn payload_string_vec(
    payload: &Map<String, Value>,
    key: &str,
    fallback: Option<&String>,
) -> Vec<String> {
    payload
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_else(|| split_attr_list(fallback))
}

fn payload_u64(payload: &Map<String, Value>, key: &str, fallback: Option<&String>) -> u64 {
    payload
        .get(key)
        .and_then(Value::as_u64)
        .or_else(|| fallback.and_then(|s| s.parse::<u64>().ok()))
        .unwrap_or_default()
}

fn payload_bool(payload: &Map<String, Value>, key: &str, fallback: Option<&String>) -> bool {
    payload
        .get(key)
        .and_then(Value::as_bool)
        .or_else(|| fallback.map(|v| v == "true" || v == "1"))
        .unwrap_or(false)
}

fn app_card_to_elem(card: &flare_proto::common::AppCardContent) -> Elem {
    let payload = app_card_payload(card);
    match card.card_type.as_str() {
        APP_CARD_MINI_PROGRAM => {
            let mut extra = card.attributes.clone();
            let page_path = extra.remove("page_path").unwrap_or_default();
            Elem::MiniProgram(MiniProgramElem {
                app_id: card.app_id.clone(),
                title: card.title.clone(),
                page_path: payload_string(&payload, "page_path", Some(&page_path)),
                thumbnail_url: card.thumbnail_url.clone(),
                extra,
            })
        }
        APP_CARD_VOTE => Elem::Vote(VoteElem {
            vote_id: payload_string(&payload, "vote_id", card.attributes.get("vote_id")),
            title: card.title.clone(),
            options: payload_string_vec(&payload, "options", card.attributes.get("options")),
            metadata: card.attributes.clone(),
            participant_user_ids: payload_string_vec(
                &payload,
                "participant_user_ids",
                card.attributes.get("participant_user_ids"),
            ),
        }),
        APP_CARD_TASK => Elem::Task(TaskElem {
            task_id: payload_string(&payload, "task_id", card.attributes.get("task_id")),
            title: card.title.clone(),
            status: payload_string(&payload, "status", card.attributes.get("status")),
            metadata: card.attributes.clone(),
            participant_user_ids: payload_string_vec(
                &payload,
                "participant_user_ids",
                card.attributes.get("participant_user_ids"),
            ),
        }),
        APP_CARD_SCHEDULE => Elem::Schedule(ScheduleElem {
            schedule_id: payload_string(
                &payload,
                "schedule_id",
                card.attributes.get("schedule_id"),
            ),
            title: card.title.clone(),
            start_time: payload_u64(
                &payload,
                "start_time_ms",
                card.attributes.get("start_time_ms"),
            ),
            end_time: payload_u64(&payload, "end_time_ms", card.attributes.get("end_time_ms")),
            metadata: card.attributes.clone(),
            participant_user_ids: payload_string_vec(
                &payload,
                "participant_user_ids",
                card.attributes.get("participant_user_ids"),
            ),
        }),
        APP_CARD_ANNOUNCEMENT => Elem::Announcement(AnnouncementElem {
            title: card.title.clone(),
            body: card.summary.clone(),
            pinned: payload_bool(&payload, "pinned", card.attributes.get("pinned")),
            metadata: card.attributes.clone(),
        }),
        _ => Elem::Custom(CustomElem {
            r#type: card.card_type.clone(),
            payload: card.payload.clone(),
            description: if card.summary.is_empty() {
                card.title.clone()
            } else {
                card.summary.clone()
            },
            metadata: card.attributes.clone(),
        }),
    }
}

pub(super) fn app_card_content(
    app_id: impl Into<String>,
    card_type: impl Into<String>,
    title: impl Into<String>,
) -> flare_proto::common::AppCardContent {
    flare_proto::common::AppCardContent {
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

pub(super) fn set_app_card_json_payload(
    card: &mut flare_proto::common::AppCardContent,
    payload: Value,
) {
    card.payload_schema = "json".to_string();
    card.payload = serde_json::to_vec(&payload).unwrap_or_default();
}

pub(super) fn image_info_out(o: Option<&flare_proto::common::ImageInfo>) -> Option<ImageInfoElem> {
    let i = o?;
    Some(ImageInfoElem {
        uuid: i.uuid.clone(),
        image_id: i.image_id.clone(),
        url: i.url.clone(),
        mime_type: i.mime_type.clone(),
        size: i.size,
        width: i.width,
        height: i.height,
        format: i.format,
        animated: i.animated,
        blurhash: i.blurhash.clone(),
    })
}

fn video_info_out(o: Option<&flare_proto::common::VideoInfo>) -> Option<VideoInfoElem> {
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

fn audio_info_out(o: Option<&flare_proto::common::AudioInfo>) -> Option<AudioInfoElem> {
    let a = o?;
    Some(AudioInfoElem {
        uuid: a.uuid.clone(),
        url: a.url.clone(),
        mime_type: a.mime_type.clone(),
        size: a.size,
        duration_ms: a.duration_ms,
    })
}

fn mention_out(m: &flare_proto::common::Mention) -> MentionElem {
    MentionElem {
        r#type: m.r#type,
        user_id: m.user_id.clone(),
        user_ids: m.user_ids.clone(),
        role_id: m.role_id.clone(),
        start: m.start,
        length: m.length,
    }
}

fn message_content_to_out(mc: &flare_proto::common::MessageContent) -> Option<Elem> {
    let c = mc.content.as_ref()?;
    proto_content_to_out(c)
}

pub(super) fn proto_content_to_out(c: &ProtoContent) -> Option<Elem> {
    Some(match c {
        ProtoContent::Text(t) => Elem::Text(TextElem {
            text: t.text.clone(),
            mentions: t.mentions.iter().map(mention_out).collect(),
        }),
        ProtoContent::Image(i) => Elem::Image(ImageElem {
            source: image_info_out(i.source.as_ref()),
            thumbnail: image_info_out(i.thumbnail.as_ref()),
            description: i.description.clone(),
            duration_ms: i.duration_ms,
        }),
        ProtoContent::Video(v) => Elem::Video(VideoElem {
            video_id: v.video_id.clone(),
            source: video_info_out(v.source.as_ref()),
            cover: image_info_out(v.cover.as_ref()),
            description: v.description.clone(),
        }),
        ProtoContent::Audio(a) => Elem::Audio(AudioElem {
            audio_id: a.audio_id.clone(),
            source: audio_info_out(a.source.as_ref()),
            description: a.description.clone(),
        }),
        ProtoContent::File(f) => Elem::File(FileElem {
            file_id: f.file_id.clone(),
            file_name: f.file_name.clone(),
            mime_type: f.mime_type.clone(),
            file_size: f.file_size,
            url: f.url.clone(),
            description: f.description.clone(),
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
        ProtoContent::Quote(q) => Elem::Quote(QuoteElem {
            quoted_message_id: q.quoted_message_id.clone(),
            quoted_sender_id: q.quoted_sender_id.clone(),
            quoted_text_preview: q.quoted_text_preview.clone(),
            quoted_content: q
                .quoted_content
                .as_ref()
                .and_then(|mc| message_content_to_out(mc).map(Box::new)),
            current_content: q
                .current_content
                .as_ref()
                .and_then(|mc| message_content_to_out(mc).map(Box::new)),
        }),
        ProtoContent::LinkCard(l) => Elem::LinkCard(LinkCardElem {
            url: l.url.clone(),
            title: l.title.clone(),
            description: l.description.clone(),
            thumbnail_url: l.thumbnail_url.clone(),
            site_name: l.site_name.clone(),
        }),
        ProtoContent::Forward(f) => Elem::Forward(ForwardElem {
            mode: f.mode,
            title: f.title.clone(),
            items: f
                .items
                .iter()
                .map(|it| ForwardItemElem {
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
                    message_type: it.message_type,
                    plain_text: it.plain_text.clone(),
                    content: it
                        .content
                        .as_ref()
                        .and_then(message_content_to_out)
                        .map(Box::new),
                })
                .collect(),
        }),
        ProtoContent::Thread(t) => Elem::Thread(ThreadElem {
            thread_id: t.thread_id.clone(),
            thread_title: t.thread_title.clone(),
            root_content: t
                .root_content
                .as_ref()
                .and_then(|mc| message_content_to_out(mc).map(Box::new)),
            metadata: t.attributes.clone(),
        }),
        ProtoContent::AppCard(a) => app_card_to_elem(a),
        ProtoContent::RichText(r) => Elem::RichText(RichTextElem {
            doc_json: r.doc_json.clone(),
            content_schema: r.content_schema.clone(),
            plain_text: r.plain_text.clone(),
            input_format: r.input_format.clone(),
            input_format_version: r.input_format_version,
            source_payload: r.source_attributes.clone(),
            title: r.title.clone(),
            search_text: r.search_text.clone(),
            render_hints_json: r.render_hints_json.clone(),
        }),
        ProtoContent::ImageGroup(ig) => Elem::ImageGroup(ImageGroupElem {
            images: ig
                .images
                .iter()
                .filter_map(|i| image_info_out(Some(i)))
                .collect(),
            description: ig.description.clone(),
            metadata: ig.attributes.clone(),
        }),
        ProtoContent::System(s) => Elem::System(SystemElem {
            event_kind: s.event_kind.clone(),
            body: s.body.clone(),
            data: s.attributes.clone(),
            payload: s.payload.clone(),
        }),
        ProtoContent::Notification(n) => Elem::Notification(NotificationElem {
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
        }),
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

/// 从 DecodedContent 转为可序列化结构（供 Tauri/FFI/其他接入层序列化为 JSON 等）；解析失败或 Unknown 返回 None。
pub fn decoded_content_to_elem(decoded: &DecodedContent) -> Option<Elem> {
    let c = decoded.as_content()?;
    proto_content_to_out(c)
}
