use super::*;
use serde_json::json;

fn identity() -> AppIdentity {
    AppIdentity {
        build: Some(41_020),
        distribution: Some("Play".into()),
    }
}

fn kit(blocks: &[&str], native: &[&str]) -> Value {
    json!({
        "version": 2,
        "blocks": blocks,
        "inputs": ["text", "money"],
        "formats": ["money", "percent"],
        "actions": ["operation", "page", "native"],
        "native": native,
        "renderers": ["kit.special"],
        "kinds": ["message-content", "page"],
    })
}

#[test]
fn the_descriptor_is_the_engine_vocabulary_within_the_kit_and_the_allowlist() {
    let profile = parse_profile(
        json!({
            "platform": "flutter",
            "kitVocabulary": kit(
                &["text", "chart", "from-a-newer-kit"],
                &["camera", "documentCapture", "teleport"],
            ),
            "nativeAllowlist": ["documentCapture", "clipboardWrite", "teleport"],
        }),
        &identity(),
    )
    .unwrap();
    let client = PluginClient::of(Some(&profile), &identity(), false);
    let d = &client.descriptor;
    assert_eq!(d.platform, ClientPlatform::Flutter);
    assert_eq!(d.app_build, 41_020);
    assert_eq!(d.distribution, "play");
    assert_eq!(
        d.blocks,
        BTreeSet::from(["chart".to_owned(), "text".to_owned()]),
        "a block the engine does not know is not reported"
    );
    assert_eq!(d.native, BTreeSet::from(["documentCapture".to_owned()]));
    assert_eq!(
        client.native,
        BTreeSet::from([NativeCapability::DocumentCapture])
    );
    assert_eq!(d.renderers, BTreeSet::from(["kit.special".to_owned()]));
    assert_eq!(d.kinds.len(), 2);
    assert!(d.bundle.is_none());
    d.validate().unwrap();
}

#[test]
fn bundle_delivery_is_advertised_only_when_installed() {
    let profile = parse_profile(
        json!({
            "platform": "ios",
            "kitVocabulary": kit(&["text"], &[]),
            "bundleRuntime": {"bridge": 1, "engine": "wkwebview", "engineMajor": 17},
        }),
        &identity(),
    )
    .unwrap();
    let unavailable = PluginClient::of(Some(&profile), &identity(), false).descriptor;
    let available = PluginClient::of(Some(&profile), &identity(), true).descriptor;
    assert!(unavailable.bundle.is_none());
    assert!(available.bundle.is_some());
}

#[test]
fn without_a_profile_the_client_reads_version_one_and_offers_no_native_capability() {
    let client = PluginClient::of(None, &AppIdentity::default(), true);
    assert!(client.native.is_empty());
    assert!(client.descriptor.native.is_empty());
    assert!(client.vocabulary.native.is_empty());
    assert!(client.descriptor.renderers.is_empty());
    assert!(client.descriptor.bundle.is_none());
    assert!(!client.vocabulary.blocks.contains("chart"));
    assert!(client.vocabulary.blocks.contains("text"));
    assert_eq!(client.descriptor.distribution, "unknown");
    assert_eq!(client.descriptor.app_build, 0);
    client.descriptor.validate().unwrap();
}

#[test]
fn a_profile_that_makes_no_valid_descriptor_is_refused() {
    for bad in [
        json!({"platform": "ios", "kitVocabulary": kit(&["text"], &[]), "extra": 1}),
        json!({"platform": "ios", "kitVocabulary": {"version": 0}}),
        json!({"platform": "ios", "kitVocabulary": kit(&["bad name"], &[])}),
        json!({"platform": "ios", "kitVocabulary": kit(&["text"], &[]),
                   "bundleRuntime": {"bridge": 0, "engine": "wkwebview", "engineMajor": 17}}),
        json!({"platform": "nowhere", "kitVocabulary": kit(&["text"], &[])}),
    ] {
        assert!(parse_profile(bad.clone(), &identity()).is_err(), "{bad}");
    }
}

#[test]
fn the_slot_reports_only_a_changed_profile() {
    let slot = PluginHostSlot::default();
    let profile = parse_profile(
        json!({"platform": "web", "kitVocabulary": kit(&["text"], &[])}),
        &identity(),
    )
    .unwrap();
    assert!(slot.set(profile.clone()));
    assert!(!slot.set(profile.clone()));
    let mut other = profile;
    other.native_allowlist.insert("camera".into());
    assert!(slot.set(other.clone()));
    assert_eq!(slot.profile(), Some(other));
}
