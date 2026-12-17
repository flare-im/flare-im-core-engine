use super::*;
use std::sync::Arc;
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
async fn account_media_callbacks_receive_the_scope_and_reject_retired_accounts() {
    let host = Arc::new(super::super::host::StorageHost::default());
    let callbacks = js_sys::eval(
        r#"
        globalThis.mediaHostCalls = [];
        ({
            loadSnapshot: () => "{}",
            commitOutgoing: () => {}, saveMessage: () => {},
            saveConversation: () => {}, saveCursor: () => {},
            savePendingSend: () => {}, deleteMessage: () => {},
            deleteConversation: () => {}, deletePendingSend: () => {},
            invalidateMediaCache: args => mediaHostCalls.push(args),
            cacheSentPicture: ({userId, fileId, bytes, mimeType}) => {
                if (!(bytes instanceof Uint8Array)) throw new Error("expected bytes");
                mediaHostCalls.push({userId, fileId, bytes: Array.from(bytes), mimeType});
            }
        })
    "#,
    )
    .unwrap();
    host.set(&callbacks).unwrap();
    let scope = flare_im_core_engine::storage::local_storage_scope("core", "app-a", "user-a");
    let account = StorageAccount::new(host.clone(), scope.clone());
    let store = super::super::build_account_store(
        account.clone(),
        "user-a".into(),
        super::super::account_writes(&scope),
    )
    .await
    .unwrap();
    assert!(store.media_cache_store.is_none());
    assert!(store.media_cache_admin.is_none());
    let invalidation = store.media_cache_invalidation.unwrap();
    let sent = store.sent_picture_cache.unwrap();
    invalidation.invalidate("file-a").await.unwrap();
    sent.cache_sent_picture("file-b", &[1, 2, 3], "image/png")
        .await
        .unwrap();
    account.retire();
    assert!(invalidation.invalidate("file-c").await.is_err());
    assert!(
        sent.cache_sent_picture("file-d", &[4], "image/png")
            .await
            .is_err()
    );
    let calls = js_sys::eval("JSON.stringify(mediaHostCalls)")
        .unwrap()
        .as_string()
        .unwrap();
    let calls: serde_json::Value = serde_json::from_str(&calls).unwrap();
    assert_eq!(
        calls,
        serde_json::json!([
            { "userId": scope, "fileId": "file-a" },
            { "userId": scope, "fileId": "file-b", "bytes": [1,2,3], "mimeType": "image/png" }
        ])
    );
}
