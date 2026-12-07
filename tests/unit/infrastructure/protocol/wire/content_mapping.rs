use super::decode::{image_info_out, proto_content_to_out};
use super::encode::image_info_in;
use super::mentions_from_content;
use crate::domain::content::model::message_elem::*;
use crate::domain::content::policy::preview_storage::keys;
use flare_im_core_protocol_grpc_types::common::{
    ImageFormat, message_content::Content as ProtoContent,
};
use serde_json::json;

#[test]
fn extension_app_card_payload_stays_opaque() {
    use flare_im_core_protocol_grpc_types::common::{AppCardAction, AppCardContent, Message};

    let payload = vec![0, 255, 12, 7];
    let app_card = AppCardContent {
        app_id: "example".into(),
        card_type: "example.extension".into(),
        title: "Extension title".into(),
        subtitle: "Extension subtitle".into(),
        summary: "Extension summary".into(),
        thumbnail_url: "https://example.test/thumbnail".into(),
        payload_schema: "example.extension/2".into(),
        payload: payload.clone(),
        actions: vec![AppCardAction {
            id: "open".into(),
            label: "Open".into(),
            action_type: "open_url".into(),
            target: "https://example.test/item".into(),
            attributes: [("key".into(), "value".into())].into(),
        }],
        attributes: [("version".into(), "2".into())].into(),
    };
    let wire = flare_im_core_protocol_grpc_types::common::MessageContent {
        content: Some(ProtoContent::AppCard(app_card)),
    };
    let message = crate::model::IMMessage::try_from(Message {
        content: Some(wire.clone()),
        ..Default::default()
    })
    .unwrap();
    let Some(Elem::AppCard(card)) = &message.content else {
        panic!("extension cards project to AppCard");
    };
    assert_eq!(card.payload, payload);
    assert_eq!(card.summary, "Extension summary");
    assert_eq!(message.to_proto().content.as_ref(), Some(&wire));
    let json = serde_json::to_value(Elem::AppCard(card.clone())).unwrap();
    assert_eq!(json["contentType"], "app_card");
    let decoded = Elem::from_json_value(json).unwrap();
    assert_eq!(super::encode::elem_to_message_content(&decoded), wire);
}

#[test]
fn image_info_mapping_preserves_blurhash() {
    let elem = ImageInfoElem {
        uuid: "image-1".to_string(),
        image_id: "media-1".to_string(),
        url: String::new(),
        mime_type: "image/jpeg".to_string(),
        size: 128,
        width: 16,
        height: 9,
        format: ImageFormat::Jpeg,
        animated: false,
        blurhash: "LEHV6nWB2yk8pyo0adR*.7kCMdnj".to_string(),
    };

    let proto = image_info_in(&elem);
    assert_eq!(proto.blurhash, elem.blurhash);

    let roundtrip = image_info_out(Some(&proto))
        .expect("valid format")
        .expect("image info");
    assert_eq!(roundtrip.blurhash, elem.blurhash);
}

/// The platform's card as the conversation list sums it up: `[plugin] summary` from the
/// envelope, never anything from the card data (a red packet's amount stays out).
#[test]
fn a_platform_posted_plugin_card_previews_as_its_name_and_summary() {
    let card = |envelope: serde_json::Value, summary: &str| {
        proto_content_to_out(&ProtoContent::AppCard(
            flare_im_core_protocol_grpc_types::common::AppCardContent {
                app_id: "plugin.example".into(),
                card_type: PLUGIN_MESSAGE_CARD_TYPE.into(),
                summary: summary.into(),
                payload_schema: "flare.plugin.message/v1".into(),
                payload: serde_json::to_vec(&envelope).unwrap(),
                ..Default::default()
            },
        ))
        .expect("projected")
    };
    let envelope = |display_name: Option<&str>, summary: &str| {
        let mut value = json!({
            "pluginId": "plugin.example", "contributionId": "plugin.example.card",
            "schemaVersion": 1, "summary": summary,
            "payload": {"packetId": "p1", "amountMinor": "8888", "amountText": "¥88.88"}
        });
        if let Some(name) = display_name {
            value["displayName"] = json!(name);
        }
        value
    };
    let preview = |elem: &Elem| elem_preview_storage_payload(elem);

    let named = preview(&card(envelope(Some("示例"), "恭喜发财"), ""));
    assert_eq!(named.k, keys::CUSTOM);
    assert_eq!(named.a.description.as_deref().unwrap(), "[示例] 恭喜发财");
    assert!(
        !serde_json::to_string(&named).unwrap().contains("88"),
        "{named:?}"
    );
    // No name written: the summary alone; no summary: the name alone.
    assert_eq!(
        preview(&card(envelope(None, " 午饭吃什么？ "), ""))
            .a
            .description
            .as_deref()
            .unwrap(),
        "午饭吃什么？"
    );
    assert_eq!(
        preview(&card(envelope(Some("投票"), ""), ""))
            .a
            .description
            .as_deref()
            .unwrap(),
        "[投票]"
    );
    // An envelope the SDK refuses is an ordinary custom message: its own description.
    let broken = preview(&card(json!({"pluginId": "plugin.example"}), "旧摘要"));
    assert_eq!(broken.a.description.as_deref().unwrap(), "旧摘要");
    // Any other custom message keeps its description.
    let other = Elem::Custom(CustomElem {
        r#type: "acme.sticker".into(),
        payload: Vec::new(),
        description: "[贴纸]".into(),
        metadata: Default::default(),
    });
    assert_eq!(preview(&other).a.description.as_deref().unwrap(), "[贴纸]");
}

fn text_content_with(
    mentions: Vec<flare_im_core_protocol_grpc_types::common::Mention>,
) -> flare_im_core_protocol_grpc_types::common::MessageContent {
    flare_im_core_protocol_grpc_types::common::MessageContent {
        content: Some(
            flare_im_core_protocol_grpc_types::common::message_content::Content::Text(
                flare_im_core_protocol_grpc_types::common::TextContent {
                    text: "hi".to_string(),
                    mentions,
                },
            ),
        ),
    }
}

#[test]
fn mention_all_survives_the_round_trip() {
    // 这条钉的是跨端那一段：发送侧把 @全员 写进 content，接收侧必须读回来。
    // 曾经只写不读，对端收到的 mentionAll 恒为 false。
    let content = text_content_with(vec![flare_im_core_protocol_grpc_types::common::Mention {
        r#type: flare_im_core_protocol_grpc_types::common::MentionType::All as i32,
        ..Default::default()
    }]);
    assert!(mentions_from_content(&content).mention_all);
}

#[test]
fn user_mentions_survive_the_round_trip() {
    let content = text_content_with(vec![
        flare_im_core_protocol_grpc_types::common::Mention {
            r#type: flare_im_core_protocol_grpc_types::common::MentionType::User as i32,
            user_id: "u1".to_string(),
            ..Default::default()
        },
        flare_im_core_protocol_grpc_types::common::Mention {
            r#type: flare_im_core_protocol_grpc_types::common::MentionType::Multi as i32,
            user_ids: vec!["u2".to_string(), "u1".to_string()],
            ..Default::default()
        },
    ]);
    let parsed = mentions_from_content(&content);
    assert!(!parsed.mention_all);
    assert_eq!(parsed.user_ids, vec!["u1".to_string(), "u2".to_string()]);
}
