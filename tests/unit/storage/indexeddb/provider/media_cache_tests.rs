use super::*;
use crate::account_writer::AccountWriter;
use flare_im_core_engine::storage::AccountStoreResources;
use std::future::{Future, poll_fn};
use std::sync::Arc;
use std::task::Poll;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
async fn account_media_callbacks_receive_the_scope_and_reject_retired_accounts() {
    let host = Arc::new(super::super::host::StorageHost::default());
    let callbacks = js_sys::eval(
        r#"
        globalThis.mediaHostCalls = [];
        globalThis.mediaAdmitted = Promise.withResolvers();
        globalThis.mediaWrite = Promise.withResolvers();
        ({
            loadSnapshot: () => "{}",
            commitOutgoing: () => {}, saveMessage: () => {},
            saveConversation: () => {}, saveCursor: () => {},
            savePendingSend: () => {}, deleteMessage: () => {},
            deleteConversation: () => {}, deletePendingSend: () => {},
            acquireAccountWriter: ({userId}) => () => mediaHostCalls.push({released: userId}),
            invalidateMediaCache: args => mediaHostCalls.push(args),
            cacheSentPicture: ({userId, fileId, bytes, mimeType}) => {
                if (!(bytes instanceof Uint8Array)) throw new Error("expected bytes");
                mediaHostCalls.push({userId, fileId, bytes: Array.from(bytes), mimeType});
                mediaAdmitted.resolve();
                return mediaWrite.promise;
            }
        })
    "#,
    )
    .unwrap();
    host.set(&callbacks).unwrap();
    let scope = flare_im_core_engine::storage::local_storage_scope("core", "app-a", "user-a");
    let account = StorageAccount::new(host.clone(), scope.clone());
    let writes = account_writes(&scope);
    let mut writer = AccountWriter::acquire(&account, writes.clone())
        .await
        .unwrap()
        .unwrap();
    let store = super::super::build_account_store(account, "user-a".into(), writes.clone())
        .await
        .unwrap();
    assert!(store.media_cache_store.is_none());
    assert!(store.media_cache_admin.is_none());
    let invalidation = store.media_cache_invalidation.unwrap();
    let sent = store.sent_picture_cache.unwrap();
    invalidation.invalidate("file-a").await.unwrap();
    let mut waiting = Box::pin(sent.cache_sent_picture("file-b", &[1, 2, 3], "image/png"));
    poll_fn(|cx| {
        assert!(waiting.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    let admitted = js_sys::eval("mediaAdmitted.promise")
        .unwrap()
        .dyn_into::<js_sys::Promise>()
        .unwrap();
    JsFuture::from(admitted).await.unwrap();
    drop(waiting);
    assert_eq!(writes.available_permits(), 0);
    let mut closing = Box::pin(writer.close());
    poll_fn(|cx| {
        assert!(closing.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert!(invalidation.invalidate("file-c").await.is_err());
    assert!(
        sent.cache_sent_picture("file-d", &[4], "image/png")
            .await
            .is_err()
    );
    js_sys::eval("mediaWrite.resolve()").unwrap();
    closing.await;
    let calls = js_sys::eval("JSON.stringify(mediaHostCalls)")
        .unwrap()
        .as_string()
        .unwrap();
    let calls: serde_json::Value = serde_json::from_str(&calls).unwrap();
    assert_eq!(
        calls,
        serde_json::json!([
            { "userId": scope, "fileId": "file-a" },
            { "userId": scope, "fileId": "file-b", "bytes": [1,2,3], "mimeType": "image/png" },
            { "released": scope }
        ])
    );
}
