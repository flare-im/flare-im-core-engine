use super::*;
use serde_json::json;

fn valid_manifest() -> SdkPluginManifest {
    SdkPluginManifest {
        id: "sdk.plugin.test".to_string(),
        version: "0.2.0".to_string(),
        display_name: "Test Plugin".to_string(),
        namespaces: vec!["test".to_string()],
        operations: vec![SdkPluginOperationManifest::new("test.echo")],
        events: vec![SdkPluginEventManifest {
            id: "test.event.ready".to_string(),
            description: Some("Ready event.".to_string()),
            schema: json!({
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string", "minLength": 1 }
                },
                "additionalProperties": false
            }),
        }],
        permissions: vec![SdkPluginPermissionManifest {
            id: "test.event".to_string(),
            description: "Allows test event dispatch.".to_string(),
        }],
        min_sdk_version: None,
        platforms: Vec::new(),
        ui_kits: Vec::new(),
    }
}

#[test]
fn dotted_namespaces_match_complete_segments_and_declared_operations() {
    let mut manifest = valid_manifest();
    manifest.namespaces = vec!["plugin.example".into()];
    manifest.operations = vec![SdkPluginOperationManifest::new("create")];
    assert!(manifest.owns_capability("plugin.example.create"));
    for capability in [
        "plugin.create",
        "plugin.examplex.create",
        "other.example.create",
        "plugin.example.claim",
    ] {
        assert!(!manifest.owns_capability(capability));
    }
}

#[test]
fn plugin_manifest_requires_typed_event_schema() {
    let mut manifest = valid_manifest();
    manifest.events[0].schema = json!({});

    assert!(
        manifest
            .validate("sdk.plugin.test", &["test".to_string()])
            .is_err()
    );
}

#[test]
fn plugin_manifest_rejects_duplicate_events() {
    let mut manifest = valid_manifest();
    manifest.events.push(manifest.events[0].clone());

    assert!(
        manifest
            .validate("sdk.plugin.test", &["test".to_string()])
            .is_err()
    );
}

#[test]
fn plugin_manifest_requires_typed_permission_description() {
    let mut manifest = valid_manifest();
    manifest.permissions[0].description.clear();

    assert!(
        manifest
            .validate("sdk.plugin.test", &["test".to_string()])
            .is_err()
    );
}
