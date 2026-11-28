use super::MemoryPendingSendStore;
use crate::domain::IMMessage;
use crate::domain::{PendingSendReader, PendingSendVo, PendingSendWriter};

fn pending(client_msg_id: &str, enqueued_at_ms: u64) -> PendingSendVo {
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = client_msg_id.to_string();
    message.conversation_id = "conv".to_string();
    PendingSendVo {
        client_msg_id: client_msg_id.to_string(),
        conversation_id: "conv".to_string(),
        message,
        enqueued_at_ms,
    }
}

/// 按入队时刻；入队时刻相同时按写入先后，不按 client_msg_id（与 SQLite 实现一致）。
#[tokio::test]
async fn pending_order_is_enqueue_time_then_write_order() {
    let store = MemoryPendingSendStore::new();
    store.push(pending("00-later", 8)).await.unwrap();
    for id in ["zz-first", "mm-second", "aa-third"] {
        store.push(pending(id, 7)).await.unwrap();
    }
    let ids = |rows: Vec<PendingSendVo>| {
        rows.into_iter()
            .map(|entry| entry.client_msg_id)
            .collect::<Vec<_>>()
    };
    let order = vec!["zz-first", "mm-second", "aa-third", "00-later"];
    assert_eq!(
        ids(store.list_oldest_excluding(&[], 10).await.unwrap()),
        order
    );
    assert_eq!(ids(store.list().await.unwrap()), order);
    assert_eq!(
        store.take_oldest().await.unwrap().unwrap().client_msg_id,
        "zz-first"
    );
    assert_eq!(
        ids(store
            .list_oldest_excluding(&["zz-first".to_string()], 1)
            .await
            .unwrap()),
        vec!["mm-second"]
    );
}
