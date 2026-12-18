#![cfg(target_arch = "wasm32")]

use flare_im_core_engine::model::IMMessage;
use flare_im_core_engine::storage::AccountStoreOpener;
use flare_im_core_engine_storage_indexeddb::IndexedDbAccountStore;
use std::path::Path;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

const DEPLOYMENT: &str = "history-paging-fixture";

#[wasm_bindgen(module = "/tests/history_paging_host.mjs")]
extern "C" {
    #[wasm_bindgen(catch, js_name = openHistoryPagingHost)]
    async fn open_storage_host() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = closeHistoryPagingHost)]
    async fn close_storage_host(host: &JsValue) -> Result<JsValue, JsValue>;
}

fn confirmed(seq: u64, created_at: u64) -> IMMessage {
    IMMessage {
        server_id: format!("remote-{seq}"),
        conversation_id: "timeline".into(),
        sender_id: "peer".into(),
        conversation_seq: seq,
        created_at,
        ..IMMessage::default()
    }
}

fn local(id: &str, sort_ts: u64, failed: bool) -> IMMessage {
    let mut row = IMMessage {
        client_msg_id: id.into(),
        conversation_id: "timeline".into(),
        sender_id: "me".into(),
        ..IMMessage::default()
    };
    row.local_state.is_local = true;
    row.local_state.failed = failed;
    row.local_state.sending = !failed;
    row.local_state.sort_ts = sort_ts;
    row
}

#[wasm_bindgen_test]
async fn older_page_restores_failed_sends_from_a_cold_indexeddb_store() {
    let host = open_storage_host().await.unwrap();
    let writer = IndexedDbAccountStore::default();
    writer.set_host(&host).unwrap();
    let stores = writer
        .open(Path::new(""), "app", "me", Some(DEPLOYMENT.into()))
        .await
        .unwrap();
    stores
        .messages
        .save_batch(&[
            confirmed(1, 100),
            confirmed(2, 200),
            confirmed(3, 300),
            confirmed(4, 400),
            confirmed(5, 500),
            local("failed-first", 150, true),
            local("failed-second", 350, true),
            local("sending", 510, false),
        ])
        .await
        .unwrap();
    drop(stores);
    writer.close();

    // A fresh adapter loads metadata only. The bounded read must not warm its cache with local rows.
    let reader = IndexedDbAccountStore::default();
    reader.set_host(&host).unwrap();
    let stores = reader
        .open(Path::new(""), "app", "me", Some(DEPLOYMENT.into()))
        .await
        .unwrap();
    let page = stores
        .messages
        .get_by_conversation("timeline", 5, 2)
        .await
        .unwrap();
    assert_eq!(
        page.iter()
            .map(|row| row.conversation_seq)
            .collect::<Vec<_>>(),
        [4, 3]
    );

    let unsent = stores.messages.get_local_unsent("timeline").await.unwrap();
    assert_eq!(
        unsent
            .iter()
            .map(|row| (row.client_msg_id.as_str(), row.local_state.sort_ts))
            .collect::<Vec<_>>(),
        [("failed-second", 350), ("failed-first", 150)],
    );
    assert!(
        unsent
            .iter()
            .all(|row| row.conversation_seq == 0 && row.local_state.failed)
    );
    let page = stores
        .messages
        .get_by_conversation("timeline", 3, 2)
        .await
        .unwrap();
    assert_eq!(
        page.iter()
            .map(|row| row.conversation_seq)
            .collect::<Vec<_>>(),
        [2, 1]
    );

    reader.close();
    close_storage_host(&host).await.unwrap();
}
