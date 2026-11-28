use super::decode::{image_info_out, proto_content_to_out};
use super::encode::image_info_in;
use super::*;
use crate::domain::content::policy::preview_storage::keys;
use flare_proto::common::{ImageFormat, message_content::Content as ProtoContent};
use serde_json::json;

/// A card envelope is read through a `Value` into its type, and reads exactly as the bytes read
/// straight into the type did: the same envelopes pass, the same are refused.
#[test]
fn a_card_envelope_reads_as_its_bytes_read_straight_into_the_type() {
    use flare_im_plugin_protocol::ui::PluginMessage;
    // Straight into the type, except that the SDK reads a struct from an object only.
    let typed = |bytes: &[u8]| {
        serde_json::from_slice::<PluginMessage>(bytes)
            .ok()
            .filter(|message| message.validate().is_ok())
            .filter(|_| bytes.first() != Some(&b'['))
    };
    let valid = r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"投票","payload":{"a":1,"a":2},"displayName":"投票"}"#;
    let pad = |len: usize| {
        let head = r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"s","payload":{"x":""#;
        let tail = r#""}}"#;
        format!("{head}{}{tail}", "a".repeat(len - head.len() - tail.len()))
    };
    let cases = [
            valid.to_owned(),
            // An object that repeats a key, known or not.
            r#"{"pluginId":"example.poll","pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"s","payload":{}}"#.to_owned(),
            r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"s","payload":{},"x":1,"x":1}"#.to_owned(),
            // The fields in order, as an array.
            r#"["example.poll","example.poll.card",1,"s",{}]"#.to_owned(),
            r#"["example.poll","example.poll.card",1,"s",{},"投票"]"#.to_owned(),
            r#"["example.poll","example.poll.card",1]"#.to_owned(),
            // An unknown field, a missing one, a null display name, a wrong type.
            r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"s","payload":{},"extra":1}"#.to_owned(),
            r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"s"}"#.to_owned(),
            r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"s","payload":null,"displayName":null}"#.to_owned(),
            r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":"1","summary":"s","payload":{}}"#.to_owned(),
            r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1.0,"summary":"s","payload":{}}"#.to_owned(),
            // Envelopes that read but are not valid.
            r#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":2,"summary":"s","payload":{}}"#.to_owned(),
            r#"{"pluginId":"example.poll","contributionId":"other.poll.card","schemaVersion":1,"summary":"s","payload":{}}"#.to_owned(),
            // Not an envelope at all.
            format!("{valid} x"),
            "\"s\"".to_owned(),
            "1".to_owned(),
            "null".to_owned(),
            String::new(),
            "{".to_owned(),
            pad(MAX_PLUGIN_CARD_ENVELOPE_BYTES),
        ];
    for bytes in &cases {
        assert_eq!(
            plugin_card_envelope(bytes.as_bytes()),
            typed(bytes.as_bytes()),
            "{bytes}"
        );
    }
    assert!(plugin_card_envelope(valid.as_bytes()).is_some());
    assert!(
        plugin_card_envelope(cases[3].as_bytes()).is_none(),
        "fields in order as an array are refused"
    );
    assert!(plugin_card_envelope(pad(MAX_PLUGIN_CARD_ENVELOPE_BYTES).as_bytes()).is_some());
    // Bytes over the cap are not read, though the envelope in them would pass.
    let over = format!(
        "{valid}{}",
        " ".repeat(MAX_PLUGIN_CARD_ENVELOPE_BYTES + 1 - valid.len())
    );
    assert!(typed(over.as_bytes()).is_some());
    assert_eq!(plugin_card_envelope(over.as_bytes()), None);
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
        format: ImageFormat::Jpeg as i32,
        animated: false,
        blurhash: "LEHV6nWB2yk8pyo0adR*.7kCMdnj".to_string(),
    };

    let proto = image_info_in(&elem);
    assert_eq!(proto.blurhash, elem.blurhash);

    let roundtrip = image_info_out(Some(&proto)).expect("image info");
    assert_eq!(roundtrip.blurhash, elem.blurhash);
}

/// The platform's card as the conversation list sums it up: `[plugin] summary` from the
/// envelope, never anything from the card data (a red packet's amount stays out).
#[test]
fn a_platform_posted_plugin_card_previews_as_its_name_and_summary() {
    let card = |envelope: serde_json::Value, summary: &str| {
        proto_content_to_out(&ProtoContent::AppCard(
            flare_proto::common::AppCardContent {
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
    assert_eq!(named.a["d"], "[示例] 恭喜发财");
    assert!(
        !serde_json::to_string(&named).unwrap().contains("88"),
        "{named:?}"
    );
    // No name written: the summary alone; no summary: the name alone.
    assert_eq!(
        preview(&card(envelope(None, " 午饭吃什么？ "), "")).a["d"],
        "午饭吃什么？"
    );
    assert_eq!(
        preview(&card(envelope(Some("投票"), ""), "")).a["d"],
        "[投票]"
    );
    // An envelope the SDK refuses is an ordinary custom message: its own description.
    let broken = preview(&card(json!({"pluginId": "plugin.example"}), "旧摘要"));
    assert_eq!(broken.a["d"], "旧摘要");
    // Any other custom message keeps its description.
    let other = Elem::Custom(CustomElem {
        r#type: "acme.sticker".into(),
        payload: Vec::new(),
        description: "[贴纸]".into(),
        metadata: Default::default(),
    });
    assert_eq!(preview(&other).a["d"], "[贴纸]");
}
