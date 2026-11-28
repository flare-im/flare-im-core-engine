use super::*;

#[test]
fn storage_config_deserializes_without_encryption_for_existing_json() {
    let config: StorageConfig =
        crate::domain::content::policy::json::from_value(serde_json::json!({
            "kind": "sqlite",
            "namespace": "flare",
            "tenant_id": "0",
            "user_id": "alice",
            "path": null
        }))
        .expect("storage config");

    assert_eq!(config.kind, StorageKind::Sqlite);
    assert!(!config.encryption.is_enabled());
}

#[test]
fn storage_encryption_config_follows_runtime_snake_case_json() {
    let config = StorageConfig {
        kind: StorageKind::Sqlite,
        namespace: "flare".to_string(),
        tenant_id: "0".to_string(),
        user_id: "alice".to_string(),
        path: None,
        encryption: StorageEncryptionConfig {
            enabled: true,
            key_namespace: Some("secure namespace".to_string()),
            key_name: Some("local db key".to_string()),
        },
    };

    let json = serde_json::to_value(&config).expect("serialize");
    assert!(json.get("encryption").is_some());
    assert!(json["encryption"].get("key_namespace").is_some());
    assert!(json["encryption"].get("keyNamespace").is_none());
}
