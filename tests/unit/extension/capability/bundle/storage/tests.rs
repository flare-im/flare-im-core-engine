use super::*;
use crate::infrastructure::persistence::MemoryPluginBundleStorage;
use flare_im_plugin_sdk_protocol::bridge::{StorageKeyParams, StorageKeysParams, StorageSetParams};

fn scope(plugin: &str) -> PluginBundleStorageScope {
    PluginBundleStorageScope {
        app_id: "t1".into(),
        user_id: "u1".into(),
        plugin_id: plugin.into(),
    }
}

#[tokio::test]
async fn storage_requests_round_trip_within_the_plugin_namespace() {
    let store = MemoryPluginBundleStorage::new();
    let set = BridgeRequest::StorageSet(StorageSetParams {
        key: "draft/1".into(),
        value: json!({"title": "x"}),
    });
    assert_eq!(run_storage(&store, &scope("a"), &set).await, Ok(json!({})));
    let get = BridgeRequest::StorageGet(StorageKeyParams {
        key: "draft/1".into(),
    });
    assert_eq!(
        run_storage(&store, &scope("a"), &get).await,
        Ok(json!({"value": {"title": "x"}}))
    );
    assert_eq!(
        run_storage(&store, &scope("b"), &get).await,
        Ok(json!({"value": null})),
        "another plugin's namespace is empty"
    );
    let keys = BridgeRequest::StorageKeys(StorageKeysParams {
        prefix: Some("draft/".into()),
    });
    assert_eq!(
        run_storage(&store, &scope("a"), &keys).await,
        Ok(json!({"keys": ["draft/1"]}))
    );
}

#[tokio::test]
async fn the_quota_answers_quota_exceeded() {
    let store = MemoryPluginBundleStorage::new();
    let chunk = json!("x".repeat(60 * 1024));
    let mut last = Ok(json!({}));
    for i in 0..20 {
        last = run_storage(
            &store,
            &scope("a"),
            &BridgeRequest::StorageSet(StorageSetParams {
                key: format!("k{i}"),
                value: chunk.clone(),
            }),
        )
        .await;
        if last.is_err() {
            break;
        }
    }
    assert_eq!(last, Err(BridgeErrorCode::QuotaExceeded));
}
