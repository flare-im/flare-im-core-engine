use super::*;
use flare_im_plugin_sdk_protocol::bridge::{
    MAX_BRIDGE_STORAGE_BYTES, MAX_BRIDGE_STORAGE_VALUE_BYTES,
};
use serde_json::json;

fn scope(plugin: &str) -> PluginBundleStorageScope {
    PluginBundleStorageScope {
        app_id: "t1".into(),
        user_id: "u1".into(),
        plugin_id: plugin.into(),
    }
}

#[tokio::test]
async fn namespaces_are_per_plugin_and_signing_out_clears_them() {
    let store = MemoryPluginBundleStorage::new();
    store.set(&scope("a"), "k", &json!(1)).await.unwrap();
    assert_eq!(store.get(&scope("b"), "k").await.unwrap(), None);
    assert_eq!(store.get(&scope("a"), "k").await.unwrap(), Some(json!(1)));
    store.set(&scope("a"), "list/2", &json!([2])).await.unwrap();
    assert_eq!(
        store.keys(&scope("a"), Some("list/")).await.unwrap(),
        vec!["list/2".to_owned()]
    );
    assert!(store.remove(&scope("a"), "k").await.unwrap());
    assert!(!store.remove(&scope("a"), "k").await.unwrap());
    assert_eq!(store.clear_user("t1", "u1").await.unwrap(), 1);
    assert!(store.keys(&scope("a"), None).await.unwrap().is_empty());
}

#[tokio::test]
async fn values_keys_and_the_quota_are_bounded() {
    let store = MemoryPluginBundleStorage::new();
    assert!(store.set(&scope("a"), "k", &Value::Null).await.is_err());
    assert!(store.set(&scope("a"), "bad key", &json!(1)).await.is_err());
    let big = json!("x".repeat(MAX_BRIDGE_STORAGE_VALUE_BYTES));
    assert!(store.set(&scope("a"), "k", &big).await.is_err());
    let chunk = json!("x".repeat(MAX_BRIDGE_STORAGE_VALUE_BYTES - 16));
    let fits = MAX_BRIDGE_STORAGE_BYTES / (MAX_BRIDGE_STORAGE_VALUE_BYTES - 8);
    for i in 0..fits {
        store
            .set(&scope("a"), &format!("k{i}"), &chunk)
            .await
            .unwrap();
    }
    let error = store
        .set(&scope("a"), "one-more", &chunk)
        .await
        .unwrap_err();
    assert!(crate::extension::capability::port::is_bundle_storage_quota_error(&error));
    // Replacing a key counts its old value out.
    store.set(&scope("a"), "k0", &chunk).await.unwrap();
    // Another plugin has its own quota.
    store.set(&scope("b"), "one-more", &chunk).await.unwrap();
}
