//! The bridge's `storage.*` methods over the user store's bundle storage
//! ([`crate::extension::capability::port::PluginBundleStorage`]): one namespace per plugin of the
//! signed-in user, at most 1 MiB, a value at most 64 KiB.
use flare_im_plugin_sdk_protocol::bridge::{
    BridgeErrorCode, BridgeRequest, StorageGetResult, StorageKeysResult,
};
use serde_json::{Value, json};

use crate::extension::capability::port::{PluginBundleStorage, PluginBundleStorageScope};

/// The result of a storage request, or the bridge code it fails with.
pub async fn run_storage(
    store: &dyn PluginBundleStorage,
    scope: &PluginBundleStorageScope,
    request: &BridgeRequest,
) -> Result<Value, BridgeErrorCode> {
    let failed = |error: crate::CoreSdkError| super::broker::bridge_error_of(&error).code;
    match request {
        BridgeRequest::StorageGet(params) => {
            let value = store.get(scope, &params.key).await.map_err(failed)?;
            serde_json::to_value(StorageGetResult {
                value: value.unwrap_or(Value::Null),
            })
            .map_err(|_| BridgeErrorCode::Internal)
        }
        BridgeRequest::StorageSet(params) => {
            if params.value.is_null() {
                return Err(BridgeErrorCode::InvalidParams);
            }
            store
                .set(scope, &params.key, &params.value)
                .await
                .map_err(failed)?;
            Ok(json!({}))
        }
        BridgeRequest::StorageRemove(params) => {
            let removed = store.remove(scope, &params.key).await.map_err(failed)?;
            Ok(json!({ "removed": removed }))
        }
        BridgeRequest::StorageKeys(params) => {
            let keys = store
                .keys(scope, params.prefix.as_deref())
                .await
                .map_err(failed)?;
            serde_json::to_value(StorageKeysResult { keys }).map_err(|_| BridgeErrorCode::Internal)
        }
        _ => Err(BridgeErrorCode::MethodNotFound),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/extension/capability/bundle/storage/tests.rs"]
mod tests;
