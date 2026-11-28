use std::sync::Arc;

use crate::application::commands::{DomainCursor, DomainId};
use crate::domain::SyncCursorReader;
use crate::infrastructure::persistence::MemorySyncCursorStore;

use super::{DeviceGlobalSyncPoint, DeviceGlobalSyncPointStore};

#[tokio::test]
async fn global_sync_point_round_trips_without_conversation_cursor_shape() {
    let cursors = Arc::new(MemorySyncCursorStore::new());
    let store = DeviceGlobalSyncPointStore::new(cursors.clone());
    let mut point = DeviceGlobalSyncPoint::new("u1", 42, 1000);
    point.set_domain_cursor(DomainId::new("im.messages"), DomainCursor::at("msg-42"));
    point.set_domain_cursor(
        DomainId::new("example.items"),
        DomainCursor::at("domain-a-7"),
    );

    store.save(&point).await.expect("save global point");
    let loaded = store.load("u1").await.expect("load global point").unwrap();

    assert_eq!(loaded.user_id, "u1");
    assert_eq!(loaded.global_seq, 42);
    assert_eq!(loaded.synced_at, 1000);
    assert_eq!(
        loaded.domain_cursor(&DomainId::new("im.messages")),
        DomainCursor::at("msg-42")
    );
    assert_eq!(
        loaded.domain_cursor(&DomainId::new("example.items")),
        DomainCursor::at("domain-a-7")
    );
    assert!(
        cursors
            .get_conversation_cursor("u1", "sync:device_global:u1")
            .await
            .unwrap()
            .is_none(),
        "global point must not pollute per-conversation SyncCursorVo shape"
    );
}

#[tokio::test]
async fn empty_domain_cursor_removes_child_cursor() {
    let mut point = DeviceGlobalSyncPoint::new("u1", 1, 10);
    let domain = DomainId::new("biz.orders");
    point.set_domain_cursor(domain.clone(), DomainCursor::at("orders-1"));
    point.set_domain_cursor(domain.clone(), DomainCursor::empty());

    assert!(point.domain_cursor(&domain).is_empty());
}
