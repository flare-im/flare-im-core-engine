use super::*;

fn attributes(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

#[test]
fn event_merge_keeps_the_newer_plugin_card_state() {
    let stored = attributes(&[
        (PLUGIN_STATE_JSON_KEY, r#"{"status":"completed"}"#),
        (PLUGIN_STATE_VERSION_KEY, "3"),
    ]);
    let merged = merge_message_event_attributes(attributes(&[("x", "1")]), stored.clone());
    assert_eq!(merged[PLUGIN_STATE_VERSION_KEY], "3");
    assert_eq!(merged["x"], "1");

    let older = attributes(&[
        (PLUGIN_STATE_JSON_KEY, r#"{"status":"open"}"#),
        (PLUGIN_STATE_VERSION_KEY, "3"),
    ]);
    let merged = merge_message_event_attributes(older, stored.clone());
    assert_eq!(merged[PLUGIN_STATE_JSON_KEY], r#"{"status":"completed"}"#);

    let newer = attributes(&[
        (PLUGIN_STATE_JSON_KEY, r#"{"status":"refunded"}"#),
        (PLUGIN_STATE_VERSION_KEY, "4"),
    ]);
    let merged = merge_message_event_attributes(newer, stored);
    assert_eq!(merged[PLUGIN_STATE_JSON_KEY], r#"{"status":"refunded"}"#);

    let state = |version: u64, based_on: Option<u64>| PluginMessageState {
        version,
        based_on_version: based_on,
        values: Default::default(),
    };
    let mut target = HashMap::new();
    assert!(write_plugin_message_state(
        &mut target,
        &state(2, Some(5)),
        "{}"
    ));
    assert_eq!(target[PLUGIN_STATE_BASED_ON_KEY], "5");
    assert!(!write_plugin_message_state(
        &mut target,
        &state(1, Some(9)),
        r#"{"a":1}"#
    ));
    assert_eq!(target[PLUGIN_STATE_BASED_ON_KEY], "5");
    assert!(write_plugin_message_state(
        &mut target,
        &state(2, None),
        r#"{"a":2}"#
    ));
    assert_eq!(target[PLUGIN_STATE_JSON_KEY], r#"{"a":2}"#);
    assert!(
        !target.contains_key(PLUGIN_STATE_BASED_ON_KEY),
        "basedOnVersion describes the values written with it"
    );
}

#[test]
fn overwrites_carry_the_local_layer_with_its_based_on_version() {
    let stored = attributes(&[
        (PLUGIN_STATE_JSON_KEY, r#"{"canClose":true}"#),
        (PLUGIN_STATE_VERSION_KEY, "3"),
        (PLUGIN_STATE_BASED_ON_KEY, "7"),
    ]);
    let mut incoming = attributes(&[("x", "1")]);
    carry_plugin_message_state(&mut incoming, &stored);
    assert_eq!(incoming[PLUGIN_STATE_BASED_ON_KEY], "7");
    assert_eq!(incoming[PLUGIN_STATE_VERSION_KEY], "3");
    let mut unversioned = stored.clone();
    unversioned.remove(PLUGIN_STATE_BASED_ON_KEY);
    let mut incoming = attributes(&[(PLUGIN_STATE_BASED_ON_KEY, "9")]);
    carry_plugin_message_state(&mut incoming, &unversioned);
    assert!(!incoming.contains_key(PLUGIN_STATE_BASED_ON_KEY));
}

#[test]
fn plugin_shared_state_keeps_the_higher_version_across_overwrites() {
    let state = |version: u64| SharedState {
        entity: "poll-1".into(),
        version,
        values: serde_json::json!({"n": version})
            .as_object()
            .unwrap()
            .clone(),
    };
    let mut stored = HashMap::new();
    assert_eq!(
        write_plugin_shared_state(&mut stored, &state(3)),
        SharedStateOrder::Newer
    );
    assert_eq!(
        write_plugin_shared_state(&mut stored, &state(3)),
        SharedStateOrder::Same
    );
    assert_eq!(
        write_plugin_shared_state(&mut stored, &state(2)),
        SharedStateOrder::Older
    );
    assert_eq!(stored[PLUGIN_SHARED_STATE_JSON_KEY], r#"{"n":3}"#);

    // A row without the layer (an edit, a receipt) keeps the stored one, entity included.
    let merged = merge_message_event_attributes(attributes(&[("x", "1")]), stored.clone());
    assert_eq!(merged[PLUGIN_SHARED_STATE_VERSION_KEY], "3");
    assert_eq!(merged[PLUGIN_SHARED_ENTITY_KEY], "poll-1");
    // History with the same or an older version keeps the stored one.
    for version in ["3", "1"] {
        let wire = attributes(&[
            (PLUGIN_SHARED_STATE_JSON_KEY, r#"{"n":0}"#),
            (PLUGIN_SHARED_STATE_VERSION_KEY, version),
        ]);
        let merged = merge_message_event_attributes(wire, stored.clone());
        assert_eq!(merged[PLUGIN_SHARED_STATE_JSON_KEY], r#"{"n":3}"#);
        assert_eq!(merged[PLUGIN_SHARED_STATE_VERSION_KEY], "3");
    }
    // A newer snapshot from history replaces it.
    let wire = attributes(&[
        (PLUGIN_SHARED_STATE_JSON_KEY, r#"{"n":5}"#),
        (PLUGIN_SHARED_STATE_VERSION_KEY, "5"),
    ]);
    let merged = merge_message_event_attributes(wire, stored);
    assert_eq!(merged[PLUGIN_SHARED_STATE_JSON_KEY], r#"{"n":5}"#);
    assert_eq!(merged[PLUGIN_SHARED_ENTITY_KEY], "poll-1");
}
