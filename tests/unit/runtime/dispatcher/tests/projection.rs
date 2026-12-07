use super::waterline::waterline_dispatcher;
use super::*;

#[tokio::test]
async fn projection_receipts_compact_interleaved_operations_at_the_proven_cursor() {
    let stores = crate::infrastructure::persistence::in_memory_im_provider();
    let dispatcher =
        waterline_dispatcher(stores.clone(), Arc::new(RecordingSessionSyncRunner::new()));
    for seq in (1..=31).step_by(2) {
        if seq > 1 {
            dispatcher
                .applied_event_seqs
                .record("compact", seq - 1)
                .await;
        }
        let message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
            server_id: format!("m-{seq}"),
            client_msg_id: format!("c-{seq}"),
            conversation_id: "compact".into(),
            sender_id: "u2".into(),
            conversation_seq: seq,
            ..Default::default()
        })
        .unwrap();
        assert!(dispatcher.persist_durable_batch(&[message], "u1").await);
    }
    let conversation = stores.conversations.get("compact").await.unwrap().unwrap();
    let receipt = crate::domain::message_projection_receipt(&conversation).unwrap();
    assert_eq!(conversation.unread_count, 16);
    assert_eq!(
        receipt.ranges.len(),
        2,
        "operation gaps cannot grow the receipt without bound"
    );
    assert_eq!(
        stores
            .cursors
            .get_conversation_cursor("u1", "compact")
            .await
            .unwrap()
            .unwrap()
            .last_seq,
        31
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn snapshot_projection_failure_does_not_return_a_cutover_watermark() {
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    let bus = EventBus::new();
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        EventDeduper::new(Some(32)),
        test_notification_pipeline(bus),
    );
    let row = flare_im_core_protocol_grpc_types::common::SnapshotConversationRow {
        conversation_id: "snapshot-retry".into(),
        messages: vec![flare_im_core_protocol_grpc_types::common::Message {
            server_id: "snapshot-message".into(),
            client_msg_id: "snapshot-client".into(),
            conversation_id: "snapshot-retry".into(),
            sender_id: "u2".into(),
            conversation_seq: 10,
            ..Default::default()
        }],
        last_conversation_seq: 10,
        unread_count: 7,
        last_read_seq: 3,
        ..Default::default()
    };
    sqlx::query("CREATE TRIGGER fail_snapshot BEFORE UPDATE OF unread_count ON conversations WHEN NEW.unread_count = 7 BEGIN SELECT RAISE(ABORT, 'snapshot failed'); END")
        .execute(&pool).await.unwrap();
    assert!(
        sync_apply
            .apply_snapshot_row("u1", row.clone().into())
            .await
            .is_err()
    );
    assert!(
        stores
            .messages
            .get("snapshot-message")
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        stores
            .timeline_coverage
            .coverage("snapshot-retry")
            .await
            .unwrap()
            .ranges()
            .is_empty()
    );
    sqlx::query("DROP TRIGGER fail_snapshot")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sync_apply
            .apply_snapshot_row("u1", row.into())
            .await
            .unwrap(),
        10
    );
    let conversation = stores
        .conversations
        .get("snapshot-retry")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (conversation.unread_count, conversation.last_read_seq),
        (7, 3)
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn failed_read_and_conversation_delete_events_remain_replayable() {
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    let dispatcher =
        waterline_dispatcher(stores.clone(), Arc::new(RecordingSessionSyncRunner::new()));
    let message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
        server_id: "outgoing".into(),
        client_msg_id: "outgoing-client".into(),
        conversation_id: "event-retry".into(),
        sender_id: "u1".into(),
        conversation_seq: 1,
        status: flare_im_core_protocol_grpc_types::common::MessageStatus::Persisted as i32,
        ..Default::default()
    })
    .unwrap();
    assert!(dispatcher.persist_durable_batch(&[message], "u1").await);
    let events = [
        (
            "CREATE TRIGGER fail_event BEFORE UPDATE OF is_read ON messages BEGIN SELECT RAISE(ABORT, 'read failed'); END",
            EventPayload::Read(
                flare_im_core_protocol_grpc_types::common::ReadReceiptEvent {
                    user_id: "u2".into(),
                    read_seq: 1,
                    ..Default::default()
                },
            ),
        ),
        (
            "CREATE TRIGGER fail_event BEFORE DELETE ON conversations BEGIN SELECT RAISE(ABORT, 'delete failed'); END",
            EventPayload::ConversationDelete(Default::default()),
        ),
    ];
    for (index, (trigger, payload)) in events.into_iter().enumerate() {
        let seq = index as u64 + 2;
        let event = Event {
            event_id: format!("event-{seq}"),
            conversation_id: "event-retry".into(),
            conversation_seq: seq,
            payload: Some(payload),
            ..Default::default()
        };
        sqlx::query(trigger).execute(&pool).await.unwrap();
        dispatcher.dispatch_single_event(&event, Vec::new()).await;
        assert!(
            !dispatcher
                .applied_event_seqs
                .contains("event-retry", seq)
                .await,
            "failed event {seq} must remain unapplied"
        );
        assert!(matches!(
            dispatcher.event_deduper.claim(&event),
            crate::application::commands::EventClaim::New(_)
        ));
        sqlx::query("DROP TRIGGER fail_event")
            .execute(&pool)
            .await
            .unwrap();
        dispatcher.dispatch_single_event(&event, Vec::new()).await;
        assert!(
            dispatcher
                .applied_event_seqs
                .contains("event-retry", seq)
                .await
        );
        if index == 0 {
            assert!(
                stores
                    .messages
                    .get("outgoing")
                    .await
                    .unwrap()
                    .unwrap()
                    .is_read
            );
        } else {
            assert!(
                stores
                    .conversations
                    .get("event-retry")
                    .await
                    .unwrap()
                    .is_none()
            );
        }
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn stored_message_with_failed_projection_blocks_both_cursors_until_replay() {
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores.clone(), sync.clone());
    let message = |seq| {
        IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
            server_id: format!("server-{seq}"),
            client_msg_id: format!("client-{seq}"),
            conversation_id: "group-projection-gap".into(),
            channel_id: "group-projection-gap".into(),
            conversation_type: flare_im_core_protocol_grpc_types::common::ConversationType::Group
                as i32,
            sender_id: "u2".into(),
            conversation_seq: seq,
            ..Default::default()
        })
        .unwrap()
    };
    let mut first = message(1);
    first.mention_users = vec!["u1".into()];
    let second = message(2);
    sqlx::query("CREATE TRIGGER fail_mentions BEFORE UPDATE OF mention_count ON conversations WHEN NEW.mention_count > OLD.mention_count BEGIN SELECT RAISE(ABORT, 'projection failed'); END")
        .execute(&pool).await.unwrap();

    assert!(
        !dispatcher
            .persist_durable_batch(&[first.clone()], "u1")
            .await
    );
    assert!(stores.messages.get("server-1").await.unwrap().is_some());
    assert!(
        !dispatcher
            .local_waterline_reached("group-projection-gap", 1)
            .await
    );
    timeout(Duration::from_secs(1), sync.notify.notified())
        .await
        .expect("projection failure must trigger the existing gap repair");

    assert!(
        dispatcher
            .persist_durable_batch(std::slice::from_ref(&second), "u1")
            .await
    );
    assert!(
        !dispatcher
            .local_waterline_reached("group-projection-gap", 2)
            .await
    );
    assert!(
        stores
            .cursors
            .get_conversation_cursor("u1", "group-projection-gap")
            .await
            .unwrap()
            .is_none(),
        "later rows cannot hide an unprojected message"
    );
    stores
        .conversations
        .save_one(&crate::domain::Conversation {
            conversation_id: "group-projection-gap".into(),
            max_seq: 2,
            unread_count: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        stores
            .conversations
            .get("group-projection-gap")
            .await
            .unwrap()
            .unwrap()
            .last_read_seq,
        0,
        "a summary cannot turn a projection hole into a read prefix"
    );
    let bus = EventBus::new();
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        EventDeduper::new(Some(32)),
        test_notification_pipeline(bus),
    );
    sync_apply
        .save_cursor_with_remote("u1", "group-projection-gap", 2, &[], |_, _, _| async {
            Ok(())
        })
        .await
        .unwrap();
    assert!(
        stores
            .cursors
            .get_conversation_cursor("u1", "group-projection-gap")
            .await
            .unwrap()
            .is_none(),
        "sync cursor also requires a committed projection"
    );

    sqlx::query("DROP TRIGGER fail_mentions")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        dispatcher
            .persist_durable_batch(&[first, second], "u1")
            .await
    );
    let conversation = stores
        .conversations
        .get("group-projection-gap")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (conversation.unread_count, conversation.mention_count),
        (2, 1)
    );
    assert_eq!(
        stores
            .cursors
            .get_conversation_cursor("u1", "group-projection-gap")
            .await
            .unwrap()
            .unwrap()
            .last_seq,
        2
    );
    assert!(
        dispatcher
            .local_waterline_reached("group-projection-gap", 2)
            .await
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn persist_worker_counts_duplicate_queued_messages_and_mentions_once() {
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    let bus = EventBus::new();
    let mut events = bus.subscribe_raw();
    let dispatcher = Arc::new(Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores.clone()),
        Arc::new(RwLock::new("u1".into())),
        EventDeduper::new(Some(32)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    ));
    dispatcher.start_persist_worker();
    let mut message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
        server_id: "server-duplicate".into(),
        client_msg_id: "client-duplicate".into(),
        conversation_id: "group-duplicate".into(),
        channel_id: "group-duplicate".into(),
        conversation_type: flare_im_core_protocol_grpc_types::common::ConversationType::Group
            as i32,
        sender_id: "u2".into(),
        conversation_seq: 5,
        ..Default::default()
    })
    .unwrap();
    message.mention_users = vec!["u1".into()];
    // No await between enqueues: the current-thread worker must merge both jobs.
    for _ in 0..2 {
        dispatcher
            .persist_tx
            .get()
            .unwrap()
            .try_send(super::super::PersistJob {
                link: None,
                batch: super::super::InboundBatch::from_messages(vec![message.clone()]),
                user_id: "u1".into(),
                delivery_due: vec![],
            })
            .unwrap_or_else(|_| panic!("two jobs fit the queue"));
    }
    timeout(Duration::from_secs(2), async {
        loop {
            if matches!(
                events.recv().await.unwrap(),
                SdkEvent::Conversation(crate::events::ConversationEvent::UnreadCountChanged {
                    unread_count: 1,
                    ..
                })
            ) {
                break;
            }
        }
    })
    .await
    .expect("the merged projection commits");
    let stored = stores
        .conversations
        .get("group-duplicate")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((stored.unread_count, stored.mention_count), (1, 1));
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    assert!(dispatcher.persist_durable_batch(&[message], "u1").await);
    let replayed = stores
        .conversations
        .get("group-duplicate")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((replayed.unread_count, replayed.mention_count), (1, 1));
}
#[tokio::test]
async fn failed_message_write_cannot_advance_a_cursor_using_the_read_floor() {
    let mut stores = crate::infrastructure::persistence::in_memory_im_provider();
    stores.messages = Arc::new(MemoryMessageStore::failing());
    stores
        .conversations
        .save_one(&crate::domain::Conversation {
            conversation_id: "read-floor".into(),
            max_seq: 1,
            last_read_seq: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores.clone(), sync.clone());
    let message = repair_message("read-floor", "uncommitted".into(), 1);

    assert!(!dispatcher.persist_durable_batch(&[message], "u1").await);
    assert!(stores.messages.get("uncommitted").await.unwrap().is_none());
    assert!(
        stores
            .cursors
            .get_conversation_cursor("u1", "read-floor")
            .await
            .unwrap()
            .is_none()
    );
    timeout(Duration::from_secs(1), sync.notify.notified())
        .await
        .unwrap();
    assert_eq!(sync.message_sync_calls().await, ["read-floor:0"]);
}

#[tokio::test]
async fn repair_without_cursor_progress_keeps_the_conversation_backoff() {
    let stores = crate::infrastructure::persistence::in_memory_im_provider();
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores, sync.clone());
    let conversation_id = "unresolved";
    let message = |seq| repair_message(conversation_id, format!("server-{seq}"), seq);

    assert!(dispatcher.persist_durable_batch(&[message(3)], "u1").await);
    timeout(Duration::from_secs(1), sync.notify.notified())
        .await
        .unwrap();
    timeout(Duration::from_secs(1), async {
        loop {
            {
                let mut states = dispatcher.seq_repair_state.lock().await;
                let state = states
                    .get_mut(conversation_id)
                    .expect("the unresolved gap is tracked");
                if !state.in_flight {
                    state.next_attempt_at_ms = u64::MAX;
                    break;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    assert!(dispatcher.persist_durable_batch(&[message(4)], "u1").await);
    assert_eq!(sync.message_sync_calls().await, ["unresolved:0"]);
    let states = dispatcher.seq_repair_state.lock().await;
    let state = &states[conversation_id];
    assert!(!state.in_flight);
    assert_eq!(state.attempts, 1);
}

#[tokio::test]
async fn consecutive_realtime_messages_advance_without_loading_history() {
    let mut stores = crate::infrastructure::persistence::in_memory_im_provider();
    let messages = Arc::new(MemoryMessageStore::new());
    stores.messages = messages.clone();
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores.clone(), sync.clone());

    for seq in 1..=16 {
        let message = repair_message("consecutive", format!("server-{seq}"), seq);
        assert!(dispatcher.persist_durable_batch(&[message], "u1").await);
    }

    let cursor = stores
        .cursors
        .get_conversation_cursor("u1", "consecutive")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cursor.last_seq, 16);
    assert_eq!(messages.history_reads.load(Ordering::Relaxed), 0);
    assert!(sync.message_sync_calls().await.is_empty());
}

fn repair_message(conversation_id: &str, server_id: String, seq: u64) -> IMMessage {
    IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
        conversation_id: conversation_id.into(),
        channel_id: conversation_id.into(),
        conversation_type: flare_im_core_protocol_grpc_types::common::ConversationType::Group
            as i32,
        server_id,
        sender_id: "u2".into(),
        conversation_seq: seq,
        ..Default::default()
    })
    .unwrap()
}
