use super::*;
use crate::content::MessageBuilderService;
use crate::domain::content::model::message_elem::Elem;
use crate::domain::content::policy::rich_doc_v2::pipeline::CONTENT_SCHEMA_RICH_DOC;
use flare_proto::common::{ImageFormat, MessageType};

fn location_at(latitude: f64, longitude: f64) -> Result<IMMessage> {
    MessageBuilderService::build_location(BuildLocationRequest {
        conversation_id: "conv-1".to_string(),
        sender_id: "sender-1".to_string(),
        longitude,
        latitude,
        address: String::new(),
        title: "Pin".to_string(),
        zoom: None,
        snapshot_url: None,
        snapshot_local_path: None,
        channel_id: None,
    })
}

#[test]
fn location_coordinates_must_be_a_place() {
    for (latitude, longitude) in [
        (f64::NAN, 120.0),
        (30.0, f64::NAN),
        (f64::INFINITY, 120.0),
        (30.0, f64::NEG_INFINITY),
        (90.000_001, 0.5),
        (-90.5, 0.5),
        (30.0, 180.000_001),
        (30.0, -181.0),
        (0.0, 0.0),
        (-0.0, 0.0),
    ] {
        let error = location_at(latitude, longitude).expect_err("not a place");
        assert_eq!(error.code(), Some(ErrorCode::InvalidParameter));
        assert_eq!(
            error.reason(),
            "sdk.message.location.invalid_coordinate",
            "({latitude}, {longitude})"
        );
    }
}

#[test]
fn location_coordinates_on_the_equator_or_the_edges_are_places() {
    for (latitude, longitude) in [
        (0.0, 100.0),
        (30.2, 0.0),
        (90.0, 180.0),
        (-90.0, -180.0),
        (30.2, 120.1),
    ] {
        location_at(latitude, longitude).expect("a place");
    }
}

fn link_request(url: &str) -> BuildLinkCardRequest {
    BuildLinkCardRequest {
        conversation_id: "conv-1".to_string(),
        sender_id: "sender-1".to_string(),
        url: url.to_string(),
        channel_id: None,
        title: None,
        description: None,
        thumbnail_url: None,
        site_name: None,
    }
}

fn image_info(id: &str) -> ImageInfo {
    ImageInfo {
        uuid: id.to_string(),
        image_id: id.to_string(),
        url: format!("https://flare.test/{id}.jpg"),
        mime_type: "image/jpeg".to_string(),
        size: 1024,
        width: 320,
        height: 180,
        format: ImageFormat::Jpeg as i32,
        animated: false,
        blurhash: String::new(),
    }
}

fn elem_kind(message: &IMMessage) -> &'static str {
    match message.content.as_ref().expect("message content") {
        Elem::Text(_) => "text",
        Elem::Image(_) => "image",
        Elem::Video(_) => "video",
        Elem::Audio(_) => "audio",
        Elem::File(_) => "file",
        Elem::Location(_) => "location",
        Elem::Card(_) => "card",
        Elem::Sticker(_) => "sticker",
        Elem::Emoji(_) => "emoji",
        Elem::Quote(_) => "quote",
        Elem::LinkCard(_) => "link_card",
        Elem::Forward(_) => "forward",
        Elem::Thread(_) => "thread",
        Elem::MiniProgram(_) => "mini_program",
        Elem::RichText(_) => "rich_text",
        Elem::ImageGroup(_) => "image_group",
        Elem::System(_) => "system",
        Elem::Notification(_) => "notification",
        Elem::Vote(_) => "vote",
        Elem::Task(_) => "task",
        Elem::Schedule(_) => "schedule",
        Elem::Announcement(_) => "announcement",
        Elem::Custom(_) => "custom",
        Elem::Placeholder(_) => "placeholder",
    }
}

fn assert_message_shape(
    name: &str,
    message: &IMMessage,
    expected_type: MessageType,
    expected_elem: &'static str,
) {
    assert_eq!(message.conversation_id, "conv-1", "{name}: conversation id");
    assert_eq!(message.sender_id, "sender-1", "{name}: sender id");
    assert_eq!(
        message.message_type, expected_type as i32,
        "{name}: message_type"
    );
    assert_eq!(elem_kind(message), expected_elem, "{name}: elem kind");
}

#[test]
fn build_all_supported_message_types_to_strong_elem_contracts() {
    let source =
        MessageBuilderService::build_text("conv-src", "sender-1", "source", None, false, &[])
            .expect("source text");
    let quoted = ContentBuilder::text("quoted source").build();
    let rich_doc_json = r#"{"type":"doc","version":2,"children":[]}"#;
    let mut extra = HashMap::new();
    extra.insert("scope".to_string(), "all".to_string());

    let cases: Vec<(&str, MessageType, &'static str, IMMessage)> = vec![
        (
            "text",
            MessageType::Text,
            "text",
            MessageBuilderService::build_text("conv-1", "sender-1", "hello", None, true, &[])
                .expect("text"),
        ),
        (
            "quote",
            MessageType::Quote,
            "quote",
            MessageBuilderService::build_quote(
                "conv-1",
                "sender-1",
                "quoted-message-1",
                "reply",
                Some("alice"),
                Some("quoted source"),
                Some(quoted.clone()),
            )
            .expect("quote"),
        ),
        (
            "thread",
            MessageType::Text,
            "text",
            MessageBuilderService::build_thread_reply("conv-1", "sender-1", "thread-1", "reply")
                .expect("thread"),
        ),
        (
            "forward",
            MessageType::Forward,
            "forward",
            MessageBuilderService::build_forward(
                "conv-1",
                "sender-1",
                false,
                "forward",
                std::slice::from_ref(&source),
            )
            .expect("forward"),
        ),
        (
            "image",
            MessageType::Image,
            "image",
            MessageBuilderService::build_image("conv-1", "sender-1", "image-1", None)
                .expect("image"),
        ),
        (
            "image_with_thumbnail",
            MessageType::Image,
            "image",
            MessageBuilderService::build_image_with_thumbnail(
                "conv-1",
                "sender-1",
                "image-source-1",
                "image-thumbnail-1",
                None,
            )
            .expect("image thumbnail"),
        ),
        (
            "image_group",
            MessageType::ImageGroup,
            "image_group",
            MessageBuilderService::build_image_group(
                "conv-1",
                "sender-1",
                vec![image_info("image-a"), image_info("image-b")],
                "album",
                HashMap::new(),
                None,
            )
            .expect("image group"),
        ),
        (
            "video",
            MessageType::Video,
            "video",
            MessageBuilderService::build_video("conv-1", "sender-1", "video-1", None)
                .expect("video"),
        ),
        (
            "audio",
            MessageType::Audio,
            "audio",
            MessageBuilderService::build_audio("conv-1", "sender-1", "audio-1", None)
                .expect("audio"),
        ),
        (
            "file",
            MessageType::File,
            "file",
            MessageBuilderService::build_file("conv-1", "sender-1", "file-1", None).expect("file"),
        ),
        (
            "location",
            MessageType::Location,
            "location",
            MessageBuilderService::build_location(BuildLocationRequest {
                conversation_id: "conv-1".to_string(),
                sender_id: "sender-1".to_string(),
                longitude: 120.1,
                latitude: 30.2,
                address: "Hangzhou".to_string(),
                title: "Office".to_string(),
                zoom: Some(16),
                snapshot_url: Some("https://flare.test/map.png".to_string()),
                snapshot_local_path: None,
                channel_id: None,
            })
            .expect("location"),
        ),
        (
            "card",
            MessageType::Card,
            "card",
            MessageBuilderService::build_card(BuildCardRequest {
                conversation_id: "conv-1".to_string(),
                sender_id: "sender-1".to_string(),
                id: "user-1".to_string(),
                card_type: "user".to_string(),
                title: "Alice".to_string(),
                subtitle: "Engineer".to_string(),
                avatar: "https://flare.test/avatar.png".to_string(),
                channel_id: None,
                attributes: None,
            })
            .expect("card"),
        ),
        (
            "sticker",
            MessageType::Sticker,
            "sticker",
            MessageBuilderService::build_sticker_with(BuildStickerRequest {
                conversation_id: "conv-1".to_string(),
                sender_id: "sender-1".to_string(),
                sticker_id: "sticker-1".to_string(),
                channel_id: None,
                package_id: Some("pack-1".to_string()),
                url: Some("https://flare.test/sticker.webp".to_string()),
                width: 128,
                height: 128,
                sticker_format: Some("webp".to_string()),
            })
            .expect("sticker"),
        ),
        (
            "emoji",
            MessageType::Emoji,
            "emoji",
            MessageBuilderService::build_emoji("conv-1", "sender-1", "🙂", None).expect("emoji"),
        ),
        (
            "link_card",
            MessageType::LinkCard,
            "link_card",
            MessageBuilderService::build_link_card(BuildLinkCardRequest {
                conversation_id: "conv-1".to_string(),
                sender_id: "sender-1".to_string(),
                url: "https://flare.test/post".to_string(),
                channel_id: None,
                title: Some("Post".to_string()),
                description: Some("A post".to_string()),
                thumbnail_url: Some("https://flare.test/thumb.png".to_string()),
                site_name: Some("Flare".to_string()),
            })
            .expect("link card"),
        ),
        (
            "mini_program",
            MessageType::AppCard,
            "mini_program",
            MessageBuilderService::build_mini_program(BuildMiniProgramRequest {
                conversation_id: "conv-1".to_string(),
                sender_id: "sender-1".to_string(),
                app_id: "flare.todo".to_string(),
                channel_id: None,
                title: Some("Todo".to_string()),
                page_path: Some("/home".to_string()),
                thumbnail_url: Some("https://flare.test/app.png".to_string()),
                extra: Some(extra.clone()),
            })
            .expect("mini program"),
        ),
        (
            "rich_doc",
            MessageType::RichText,
            "rich_text",
            MessageBuilderService::build_rich_doc(BuildRichDocRequest {
                conversation_id: "conv-1".to_string(),
                sender_id: "sender-1".to_string(),
                doc_json: rich_doc_json.to_string(),
                content_schema: CONTENT_SCHEMA_RICH_DOC.to_string(),
                plain_text: "doc".to_string(),
                channel_id: None,
                input_format: Some("markdown".to_string()),
                input_format_version: Some(2),
                source_payload: Some(extra.clone()),
                title: Some("Doc".to_string()),
                search_text: Some("doc".to_string()),
                render_hints_json: Some("{}".to_string()),
            })
            .expect("rich doc"),
        ),
        (
            "system",
            MessageType::System,
            "system",
            MessageBuilderService::build_system("conv-1", "sender-1", "member_joined", "joined")
                .expect("system"),
        ),
        (
            "notification",
            MessageType::Notification,
            "notification",
            MessageBuilderService::build_notification("conv-1", "sender-1", "Notice", "Body")
                .expect("notification"),
        ),
        (
            "vote",
            MessageType::AppCard,
            "vote",
            MessageBuilderService::build_vote(
                "conv-1",
                "sender-1",
                "vote-1",
                "Vote",
                vec!["A".to_string(), "B".to_string()],
                None,
                Some(vec!["u1".to_string(), "u2".to_string()]),
            )
            .expect("vote"),
        ),
        (
            "task",
            MessageType::AppCard,
            "task",
            MessageBuilderService::build_task(
                "conv-1",
                "sender-1",
                "task-1",
                "Task",
                None,
                Some("open"),
                Some(vec!["u1".to_string()]),
            )
            .expect("task"),
        ),
        (
            "schedule",
            MessageType::AppCard,
            "schedule",
            MessageBuilderService::build_schedule(BuildScheduleRequest {
                conversation_id: "conv-1".to_string(),
                sender_id: "sender-1".to_string(),
                schedule_id: "schedule-1".to_string(),
                title: "Standup".to_string(),
                channel_id: None,
                start_time_ms: 1_782_000_000_000,
                end_time_ms: 1_782_003_600_000,
                participant_user_ids: Some(vec!["u1".to_string()]),
            })
            .expect("schedule"),
        ),
        (
            "announcement",
            MessageType::AppCard,
            "announcement",
            MessageBuilderService::build_announcement("conv-1", "sender-1", "Announcement", "Body")
                .expect("announcement"),
        ),
        (
            "custom",
            MessageType::Custom,
            "custom",
            MessageBuilderService::build_custom("conv-1", "sender-1", "biz.custom", None)
                .expect("custom"),
        ),
        (
            "placeholder",
            MessageType::Placeholder,
            "placeholder",
            MessageBuilderService::build_placeholder("conv-1", "sender-1", "encrypted")
                .expect("placeholder"),
        ),
    ];

    for (name, expected_type, expected_elem, message) in cases {
        assert_message_shape(name, &message, expected_type, expected_elem);
    }
}

#[test]
fn build_thread_reply_uses_typed_thread_id_and_text_content() {
    let message =
        MessageBuilderService::build_thread_reply("conv-1", "sender-1", "thread-1", "reply")
            .expect("thread");

    let Elem::Text(text) = message.content.as_ref().expect("thread reply content") else {
        panic!("text elem expected");
    };
    assert_eq!(message.thread_id.as_deref(), Some("thread-1"));
    assert_eq!(text.text, "reply");
    assert!(!message.attributes.contains_key("thread_id"));
    assert!(!message.attributes.contains_key("contentText"));
    assert!(
        message.text_preview.contains("reply"),
        "thread reply preview should include typed text: {}",
        message.text_preview
    );
}

#[test]
fn build_card_writes_attributes_to_the_card_extra() {
    let card = |attributes| {
        MessageBuilderService::build_card(BuildCardRequest {
            conversation_id: "conv-1".to_string(),
            sender_id: "sender-1".to_string(),
            id: "user-7".to_string(),
            card_type: "user".to_string(),
            title: "Ann".to_string(),
            subtitle: String::new(),
            avatar: String::new(),
            channel_id: None,
            attributes,
        })
        .expect("card")
    };
    let shared = card(Some(
        [
            ("cardType", "user"),
            ("referrerId", "user-9"),
            ("  ", "blank key"),
            (" spaced ", "kept"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
    ));
    let Some(Elem::Card(elem)) = shared.content.as_ref() else {
        panic!("card elem expected");
    };
    assert_eq!(
        elem.extra,
        [
            ("cardType", "user"),
            ("referrerId", "user-9"),
            ("spaced", "kept")
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect::<std::collections::HashMap<_, _>>(),
        "blank keys dropped, keys trimmed"
    );
    let value = serde_json::to_value(&shared).expect("serialize card");
    assert_eq!(value["content"]["extra"]["referrerId"], "user-9");
    let Some(Elem::Card(plain)) = card(None).content else {
        panic!("card elem expected");
    };
    assert!(plain.extra.is_empty());
}

#[test]
fn built_notification_roundtrips_through_binding_message_json() {
    let message = MessageBuilderService::build_notification("conv-1", "sender-1", "Notice", "Body")
        .expect("notification");

    let value = serde_json::to_value(&message).expect("serialize notification message");
    assert_eq!(value["content"]["contentType"], "notification");
    assert_eq!(value["content"]["title"], "Notice");
    assert_eq!(value["content"]["body"], "Body");

    let decoded: IMMessage = crate::domain::content::policy::json::from_value(value)
        .expect("deserialize binding notification message");

    assert_message_shape(
        "notification",
        &decoded,
        MessageType::Notification,
        "notification",
    );
}

#[test]
fn build_message_type_constraints_are_enforced() {
    let quoted_missing = MessageBuilderService::build_quote(
        "conv-1", "sender-1", "quoted-1", "reply", None, None, None,
    )
    .expect_err("quote requires quoted content");
    assert_eq!(quoted_missing.code(), Some(ErrorCode::InvalidParameter));

    let empty_group = MessageBuilderService::build_image_group(
        "conv-1",
        "sender-1",
        vec![],
        "album",
        HashMap::new(),
        None,
    )
    .expect_err("image group requires images");
    assert_eq!(empty_group.code(), Some(ErrorCode::InvalidParameter));

    let source_a = MessageBuilderService::build_text("conv-src", "sender-1", "a", None, false, &[])
        .expect("source a");
    let source_b = MessageBuilderService::build_text("conv-src", "sender-1", "b", None, false, &[])
        .expect("source b");
    let bad_forward = MessageBuilderService::build_forward(
        "conv-1",
        "sender-1",
        false,
        "forward",
        &[source_a, source_b],
    )
    .expect_err("single forward requires exactly one source");
    assert_eq!(bad_forward.code(), Some(ErrorCode::InvalidParameter));
}

/// A forward record carries each message's readable words and its sender's name: the words the conversation
/// list shows as they are (a plugin card as `[plugin] summary`, never its data), nothing for a message only a
/// type word can name, and the name the forwarder sees — never the account id. Whether a card may be forwarded
/// at all is `MessageBuildApi::create_forward`'s check: a card whose contribution does not declare
/// `forwardable`, such as a red packet, is refused there and never reaches the builder.
#[test]
fn a_forward_record_carries_readable_words_and_sender_names() {
    use crate::domain::content::model::message_elem::{CustomElem, PLUGIN_MESSAGE_CARD_TYPE};
    let text = |display: &str, snapshot: &str| {
        let mut source =
            MessageBuilderService::build_text("conv-src", "u-bob", "今晚七点见", None, false, &[])
                .expect("text source");
        source.sender_display_name = display.into();
        source.sender_name = snapshot.into();
        source
    };
    let image = MessageBuilderService::build_image("conv-src", "u-bob", "image-1", None)
        .expect("image source");
    let mut card = text("Lab Bob", "");
    card.content = Some(Elem::Custom(CustomElem {
        r#type: PLUGIN_MESSAGE_CARD_TYPE.into(),
        payload: serde_json::to_vec(&serde_json::json!({
            "pluginId": "example.poll", "contributionId": "example.poll.card",
            "schemaVersion": 1, "summary": "午饭吃什么", "displayName": "投票",
            "payload": {"pollId": "poll-1", "voters": 88}
        }))
        .expect("envelope"),
        description: String::new(),
        metadata: Default::default(),
    }));
    let sources = [
        text("Lab Bob", "Bob"),
        text("u-bob", "Bob"),
        text(" ", "u-bob"),
        image,
        card,
    ];
    let record = MessageBuilderService::build_forward("conv-1", "sender-1", true, "", &sources)
        .expect("forward");
    let Some(Elem::Forward(forward)) = record.content else {
        panic!("a forward elem");
    };
    let items: Vec<(Option<&str>, &str)> = forward
        .items
        .iter()
        .map(|item| (item.source_sender_name.as_deref(), item.plain_text.as_str()))
        .collect();
    assert_eq!(
        items,
        vec![
            (Some("Lab Bob"), "今晚七点见"),
            (Some("Bob"), "今晚七点见"),
            (None, "今晚七点见"),
            (None, ""),
            (Some("Lab Bob"), "[投票] 午饭吃什么"),
        ]
    );
    assert!(forward.items.iter().all(|item| item.content.is_some()));
    assert!(!forward.items[4].plain_text.contains("88"));
}

#[test]
fn build_text_materializes_structured_user_mentions() {
    let mention_users = vec!["10".to_string(), "12".to_string()];
    let message = MessageBuilderService::build_text(
        "conv-mentions",
        "sender-1",
        "hi @10 and @12",
        None,
        false,
        &mention_users,
    )
    .expect("text with mentions");

    assert_eq!(message.mention_users, mention_users);
    assert!(!message.mention_all);
    let Elem::Text(text) = message.content.as_ref().expect("text content") else {
        panic!("expected text content");
    };
    assert_eq!(text.mentions.len(), 2);
    assert_eq!(text.mentions[0].user_id, "10");
    assert_eq!(text.mentions[0].start, 3);
    assert_eq!(text.mentions[0].length, 3);
    assert_eq!(text.mentions[1].user_id, "12");
    assert_eq!(text.mentions[1].start, 11);
    assert_eq!(text.mentions[1].length, 3);
}

#[test]
fn nickname_mentions_survive_the_wire_round_trip() {
    let source = "😀 @林 夏 请确认，@林 夏。联系 foo@林 夏";
    let roster = [MentionCandidate {
        user_id: "u_receiver".into(),
        display_names: vec!["林 夏".into()],
    }];
    let sent = MessageBuilderService::build_resolved_text(
        "conv-mentions",
        "sender-1",
        source,
        None,
        false,
        resolve_mentions(source, &roster),
    )
    .unwrap();
    let received = IMMessage::new(sent.to_proto());
    assert_eq!(received.mention_users, ["u_receiver"]);
    let Some(Elem::Text(text)) = received.content else {
        panic!("expected text content");
    };
    assert_eq!(text.text, source);
    assert_eq!(text.mentions.len(), 2);
    assert_eq!(text.mentions[0].start, 2);
    assert!(text.mentions.iter().all(|mention| {
        text.text
            .chars()
            .skip(mention.start as usize)
            .take(mention.length as usize)
            .eq("@林 夏".chars())
    }));
}

#[test]
fn build_link_card_rejects_unsafe_url() {
    let err = MessageBuilderService::build_link_card(link_request("javascript:alert(1)"))
        .expect_err("unsafe link card url must fail");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[test]
fn build_link_card_rejects_unsafe_thumbnail_url() {
    let mut request = link_request("https://flare.test/post");
    request.thumbnail_url = Some("data:text/html,<script></script>".to_string());

    let err = MessageBuilderService::build_link_card(request)
        .expect_err("unsafe thumbnail url must fail");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[test]
fn build_link_card_accepts_https_urls() {
    let mut request = link_request("https://flare.test/post");
    request.thumbnail_url = Some("https://flare.test/thumb.png".to_string());

    MessageBuilderService::build_link_card(request).expect("https urls must pass");
}
