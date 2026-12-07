use super::*;

/// A card envelope is read through a `Value` into its type, and reads exactly as the bytes read
/// straight into the type did: the same envelopes pass, the same are refused.
#[test]
fn a_card_envelope_reads_as_its_bytes_read_straight_into_the_type() {
    use flare_im_plugin_sdk_protocol::ui::PluginMessage;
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
