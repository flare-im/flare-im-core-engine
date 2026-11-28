use super::{QueueCommand, ReliableSendQueue, ReliableSendQueueConfig};
use crate::domain::message::model::MessageStatus;
use crate::domain::{Conversation, IMMessage};
use crate::domain::{
    ConversationReader, ConversationWriter, MessageReader, MessageWriter, PendingSendReader,
    PendingSendVo, PendingSendWriter,
};
use crate::events::{EventBus, EventReceiver, MessageEvent, SdkEvent};
use crate::extension::metrics::MetricsRecorder;
use crate::infrastructure::persistence::sqlite::{
    SqliteConversationRepo, SqliteMessageRepo, SqlitePendingSendRepo,
    init_schema as sqlite_init_schema,
};
use crate::infrastructure::protocol::{Codec, PacketSender, ProtobufCodec};
use crate::runtime::session::CurrentUserIdStore;
use flare_proto::common::{
    ErrorCode as ProtoErrorCode, ErrorDetail, SendAccepted, SendAck, SendAckDurability, send_ack,
};
use sqlx::SqlitePool;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, oneshot};

/// Resolves once the queue has handled every command sent before this call, including
/// publishing whatever events handling them produced.
async fn handled(queue: &ReliableSendQueue) {
    let (done, handled) = oneshot::channel();
    queue
        .tx
        .send(QueueCommand::Handled(done))
        .await
        .expect("reliable queue closed");
    handled.await.expect("reliable queue dropped the request");
}

/// The next event the queue published. The queue publishes while it handles a command, so
/// the caller first awaits that command's response, or [`handled`] for a command without
/// one: the event is then already there, and a missing event fails at once instead of being
/// waited out.
fn published(receiver: &mut EventReceiver, what: &str) -> SdkEvent {
    receiver
        .try_recv()
        .unwrap_or_else(|error| panic!("expected {what}, nothing was published: {error:?}"))
}

fn dummy_sender() -> Arc<PacketSender> {
    Arc::new(PacketSender::new(
        Arc::new(Mutex::new(None)),
        Arc::new(ProtobufCodec) as Arc<dyn Codec>,
    ))
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn enqueue_returns_after_optimistic_message_is_persisted() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store,
        sender: dummy_sender(),
        message_store: message_store.clone(),
        current_user_id,
        bus: bus.clone(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = "client-1".to_string();
    message.conversation_id = "conv-1".to_string();
    message.sender_id = "u1".to_string();

    queue.enqueue(message).await.unwrap();

    let stored = message_store
        .get_by_client_msg_id("client-1")
        .await
        .unwrap()
        .expect("optimistic message should be visible after enqueue returns");
    assert_eq!(stored.server_id, "client-1");
    assert!(stored.local_state.sending);
    assert!(stored.local_state.is_local);

    let event = published(&mut receiver, "optimistic message event");
    match event {
        SdkEvent::Message(MessageEvent::ReceivedBatch { messages }) => {
            let optimistic = messages
                .first()
                .expect("optimistic message batch should not be empty");
            assert_eq!(optimistic.client_msg_id, "client-1");
            assert!(optimistic.local_state.sending);
            assert!(optimistic.local_state.is_local);
        }
        other => panic!("expected optimistic ReceivedBatch event, got {other:?}"),
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn ack_updates_conversation_last_message_projection_before_publish() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let conversation_store = Arc::new(SqliteConversationRepo::new(pool.clone()));
    conversation_store
        .save_one(&Conversation {
            conversation_id: "conv-ack".to_string(),
            last_message_id: Some("server-old".to_string()),
            last_sender_id: Some("u2".to_string()),
            last_message_at: Some(1_000),
            last_message_preview: Some("old".to_string()),
            max_seq: 4,
            ..Default::default()
        })
        .await
        .unwrap();
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store,
        sender: dummy_sender(),
        message_store: message_store.clone(),
        current_user_id,
        bus: bus.clone(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = "client-ack".to_string();
    message.server_id = "client-ack".to_string();
    message.conversation_id = "conv-ack".to_string();
    message.sender_id = "u1".to_string();

    queue.enqueue(message).await.unwrap();
    let optimistic_event = published(&mut receiver, "optimistic message event");
    assert!(matches!(
        optimistic_event,
        SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
    ));
    sqlx::query("CREATE TRIGGER defer_ack BEFORE DELETE ON pending_sends BEGIN SELECT RAISE(ABORT, 'disk busy'); END")
            .execute(&pool).await.unwrap();
    queue
        .on_ack(SendAck {
            client_msg_id: "client-ack".to_string(),
            conversation_id: "conv-ack".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-new".to_string(),
                conversation_seq: 5,
                server_time: 0,
                durability: SendAckDurability::Persisted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    assert!(receiver.try_recv().is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM pending_sends")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert!(message_store.get("server-new").await.unwrap().is_none());
    sqlx::query("DROP TRIGGER defer_ack")
        .execute(&pool)
        .await
        .unwrap();
    let event = tokio::time::timeout(std::time::Duration::from_secs(4), receiver.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        event,
        SdkEvent::Message(MessageEvent::SendAck { .. })
    ));
    let updated = conversation_store
        .get("conv-ack")
        .await
        .unwrap()
        .expect("conversation should exist");
    assert_eq!(updated.last_message_id.as_deref(), Some("server-new"));
    assert_eq!(updated.last_sender_id.as_deref(), Some("u1"));
    assert_eq!(updated.max_seq, 5);
    assert_ne!(updated.last_message_preview.as_deref(), Some("old"));
    assert_eq!(updated.unread_count, 0);
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn broker_ack_keeps_pending_message_recoverable() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender: dummy_sender(),
        message_store: message_store.clone(),
        current_user_id,
        bus,
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = "client-broker".to_string();
    message.server_id = "client-broker".to_string();
    message.conversation_id = "conv-broker".to_string();
    message.sender_id = "u1".to_string();

    queue.enqueue(message).await.unwrap();
    let optimistic_event = published(&mut receiver, "optimistic message event");
    assert!(matches!(
        optimistic_event,
        SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
    ));
    queue
        .on_ack(SendAck {
            client_msg_id: "client-broker".to_string(),
            conversation_id: "conv-broker".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-broker".to_string(),
                conversation_seq: 9,
                server_time: 0,
                durability: SendAckDurability::BrokerAccepted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    let event = published(&mut receiver, "broker send ack");
    assert!(matches!(
        event,
        SdkEvent::Message(MessageEvent::SendAck { .. })
    ));
    assert!(
        pending_store.get("client-broker").await.unwrap().is_some(),
        "broker ack must not clear recoverable pending state"
    );
    let local = message_store
        .get_by_client_msg_id("client-broker")
        .await
        .unwrap()
        .expect("local optimistic message should remain");
    assert!(local.local_state.sending);
    assert!(local.local_state.is_local);
    assert_eq!(local.server_id, "client-broker");
    assert_eq!(local.conversation_seq, 0);
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn broker_ack_releases_window_without_clearing_pending() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender: dummy_sender(),
        message_store,
        current_user_id,
        bus,
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(1),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });

    for client_msg_id in ["client-broker-window-1", "client-broker-window-2"] {
        let mut message = IMMessage::new(flare_proto::common::Message::default());
        message.client_msg_id = client_msg_id.to_string();
        message.server_id = client_msg_id.to_string();
        message.conversation_id = "conv-broker-window".to_string();
        message.sender_id = "u1".to_string();
        queue.enqueue(message).await.unwrap();
    }
    for _ in 0..2 {
        let optimistic_event = published(&mut receiver, "optimistic message event");
        assert!(matches!(
            optimistic_event,
            SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
        ));
    }

    queue
        .on_ack(SendAck {
            client_msg_id: "client-broker-window-1".to_string(),
            conversation_id: "conv-broker-window".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-broker-window-1".to_string(),
                conversation_seq: 1,
                server_time: 0,
                durability: SendAckDurability::BrokerAccepted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    let broker_event = published(&mut receiver, "broker send ack");
    assert!(matches!(
        broker_event,
        SdkEvent::Message(MessageEvent::SendAck { .. })
    ));
    assert!(
        pending_store
            .get("client-broker-window-1")
            .await
            .unwrap()
            .is_some(),
        "broker ack must keep first message recoverable"
    );

    queue
        .on_ack(SendAck {
            client_msg_id: "client-broker-window-2".to_string(),
            conversation_id: "conv-broker-window".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-broker-window-2".to_string(),
                conversation_seq: 2,
                server_time: 0,
                durability: SendAckDurability::Persisted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    let persisted_event = published(
        &mut receiver,
        "second persisted send ack after broker window release",
    );
    match persisted_event {
        SdkEvent::Message(MessageEvent::SendAck { ack }) => {
            assert_eq!(ack.client_msg_id, "client-broker-window-2");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(
        pending_store
            .get("client-broker-window-2")
            .await
            .unwrap()
            .is_none(),
        "persisted ack should clear the second message"
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn orphan_durable_ack_is_published() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store,
        sender: dummy_sender(),
        message_store,
        current_user_id,
        bus,
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });

    queue
        .on_ack(SendAck {
            client_msg_id: "client-orphan".to_string(),
            conversation_id: "conv-orphan".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-orphan".to_string(),
                conversation_seq: 10,
                server_time: 0,
                durability: SendAckDurability::Persisted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    let event = published(&mut receiver, "orphan durable send ack");
    match event {
        SdkEvent::Message(MessageEvent::SendAck { ack }) => {
            assert_eq!(ack.client_msg_id, "client-orphan");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn orphan_later_persisted_ack_advances_local_canonical_seq() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));

    let mut local = IMMessage::new(flare_proto::common::Message::default());
    local.server_id = "server-old".to_string();
    local.client_msg_id = "client-late-persisted".to_string();
    local.conversation_id = "conv-late-persisted".to_string();
    local.sender_id = "u1".to_string();
    local.conversation_seq = 10;
    local.status = MessageStatus::Sent as i32;
    message_store.save_batch(&[local]).await.unwrap();

    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store,
        sender: dummy_sender(),
        message_store: message_store.clone(),
        current_user_id,
        bus,
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });

    queue
        .on_ack(SendAck {
            client_msg_id: "client-late-persisted".to_string(),
            conversation_id: "conv-late-persisted".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-new".to_string(),
                conversation_seq: 42,
                server_time: 1234,
                durability: SendAckDurability::Persisted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    let event = published(&mut receiver, "orphan persisted send ack");
    assert!(matches!(
        event,
        SdkEvent::Message(MessageEvent::SendAck { .. })
    ));
    assert!(message_store.get("server-old").await.unwrap().is_none());
    let stored = message_store
        .get_by_client_msg_id("client-late-persisted")
        .await
        .unwrap()
        .expect("canonical row should remain addressable by client id");
    assert_eq!(stored.server_id, "server-new");
    assert_eq!(stored.conversation_seq, 42);
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn pipelined_queue_accepts_out_of_order_durable_acks() {
    let bus = EventBus::new();
    let metrics = MetricsRecorder::enabled(None);
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender: dummy_sender(),
        message_store,
        current_user_id,
        bus,
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(2),
        metrics: metrics.clone(),
        start_paused: false,
    });
    // Both enqueue commands are queued before the actor handles the first. The dummy sender
    // is never connected, so a send attempt fails at once and its failure halves the window;
    // queued this way, the second message is handled before the first attempt's failure can
    // shrink the window, however the runtime schedules the actor and the failing send.
    let mut responses = Vec::new();
    for client_msg_id in ["client-pipe-1", "client-pipe-2"] {
        let mut message = IMMessage::new(flare_proto::common::Message::default());
        message.client_msg_id = client_msg_id.to_string();
        message.server_id = client_msg_id.to_string();
        message.conversation_id = "conv-pipe".to_string();
        message.sender_id = "u1".to_string();
        let (resp, response) = oneshot::channel();
        queue
            .tx
            .try_send(QueueCommand::Enqueue {
                message: Box::new(message),
                resp,
            })
            .expect("the command channel has room");
        responses.push(response);
    }
    for response in responses {
        response.await.expect("queue answered").expect("enqueued");
    }
    for _ in 0..2 {
        let optimistic_event = published(&mut receiver, "optimistic message event");
        assert!(matches!(
            optimistic_event,
            SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
        ));
    }
    handled(&queue).await;
    assert_eq!(
        metrics
            .snapshot()
            .counters
            .get("reliable_queue.send_attempt_total{retry=0}")
            .copied(),
        Some(2),
        "both messages are in flight before their acks arrive"
    );

    queue
        .on_ack(SendAck {
            client_msg_id: "client-pipe-2".to_string(),
            conversation_id: "conv-pipe".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-pipe-2".to_string(),
                conversation_seq: 2,
                server_time: 0,
                durability: SendAckDurability::Persisted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    let event = published(&mut receiver, "second send ack");
    match event {
        SdkEvent::Message(MessageEvent::SendAck { ack }) => {
            assert_eq!(ack.client_msg_id, "client-pipe-2");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(
        pending_store.get("client-pipe-1").await.unwrap().is_some(),
        "first in-flight message should remain pending"
    );
    assert!(
        pending_store.get("client-pipe-2").await.unwrap().is_none(),
        "second in-flight message should be independently cleared"
    );
}

/// A message the server turned away for now waits out a backoff: still queued, no longer in
/// flight. If the ack of an earlier attempt then arrives (the server persisted it after
/// all), it settles the message at once: settling takes no send slot, and the message would
/// otherwise show as sending until the backoff ran out and a slot was free.
#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn an_ack_for_a_message_waiting_to_be_resent_settles_it_at_once() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let metrics = MetricsRecorder::enabled(None);
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender: dummy_sender(),
        message_store: message_store.clone(),
        current_user_id,
        bus,
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: metrics.clone(),
        start_paused: false,
    });
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = "client-late".to_string();
    message.server_id = "client-late".to_string();
    message.conversation_id = "conv-late".to_string();
    message.sender_id = "u1".to_string();
    queue.enqueue(message).await.unwrap();
    assert!(matches!(
        published(&mut receiver, "optimistic message event"),
        SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
    ));

    // Both acks reach the queue before it handles the first, so the backoff (a second or
    // more) cannot run out in between.
    queue
        .on_ack(SendAck {
            client_msg_id: "client-late".to_string(),
            conversation_id: "conv-late".to_string(),
            result: Some(send_ack::Result::Error(ErrorDetail {
                code: ProtoErrorCode::Unavailable as i32,
                reason: "overloaded".to_string(),
                message: "try again later".to_string(),
                track: String::new(),
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    queue
        .on_ack(SendAck {
            client_msg_id: "client-late".to_string(),
            conversation_id: "conv-late".to_string(),
            result: Some(send_ack::Result::Accepted(SendAccepted {
                server_msg_id: "server-late".to_string(),
                conversation_seq: 3,
                server_time: 0,
                durability: SendAckDurability::Persisted as i32,
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    match published(&mut receiver, "send ack of the earlier attempt") {
        SdkEvent::Message(MessageEvent::SendAck { ack }) => {
            assert_eq!(ack.client_msg_id, "client-late");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(
        pending_store.get("client-late").await.unwrap().is_none(),
        "the persisted message leaves the queue"
    );
    let stored = message_store
        .get_by_client_msg_id("client-late")
        .await
        .unwrap()
        .expect("message stays stored");
    assert_eq!(stored.server_id, "server-late");
    assert_eq!(stored.conversation_seq, 3);
    let gauges = metrics.snapshot().gauges;
    assert_eq!(gauges.get("reliable_queue.retry_backoff"), Some(&0));
    assert_eq!(gauges.get("reliable_queue.in_flight"), Some(&0));
    assert!(
        receiver.try_recv().is_err(),
        "nothing else is published for the message"
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn recover_pending_for_current_user_drops_cross_account_entries() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));

    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.server_id = "c1".to_string();
    message.client_msg_id = "c1".to_string();
    message.conversation_id = "conv-1".to_string();
    message.sender_id = "u2".to_string();
    message.local_state.sending = true;
    message.local_state.is_local = true;
    message_store.save_batch(&[message.clone()]).await.unwrap();
    pending_store
        .push(PendingSendVo {
            client_msg_id: "c1".to_string(),
            conversation_id: "conv-1".to_string(),
            message,
            enqueued_at_ms: 1,
        })
        .await
        .unwrap();
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender: dummy_sender(),
        message_store,
        current_user_id,
        bus: bus.clone(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });

    let affected = queue.resume(true).await.unwrap();
    assert_eq!(affected, vec!["c1".to_string()]);
    assert!(pending_store.list().await.unwrap().is_empty());

    let event = published(&mut receiver, "send failed");
    match event {
        SdkEvent::Message(MessageEvent::SendFailed { client_msg_id, .. }) => {
            assert_eq!(client_msg_id, "c1");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

/// A server rejection reaches the host with its typed reason: `SendFailed.error` carries
/// `ErrorDetail.reason` as the machine reason, and the old `reason` text stays as it was.
#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn a_rejected_send_reports_the_server_reason_as_the_machine_reason() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender: dummy_sender(),
        message_store,
        current_user_id,
        bus,
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = "client-card".to_string();
    message.server_id = "client-card".to_string();
    message.conversation_id = "conv-card".to_string();
    message.sender_id = "u1".to_string();
    queue.enqueue(message).await.unwrap();
    assert!(matches!(
        published(&mut receiver, "optimistic message event"),
        SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
    ));

    queue
        .on_ack(SendAck {
            client_msg_id: "client-card".to_string(),
            conversation_id: "conv-card".to_string(),
            result: Some(send_ack::Result::Error(ErrorDetail {
                code: ProtoErrorCode::PermissionDenied as i32,
                reason: "EXAMPLE_POLICY_REJECTED".to_string(),
                message: "only members can share this card".to_string(),
                track: String::new(),
            })),
            ..Default::default()
        })
        .await
        .unwrap();
    handled(&queue).await;

    assert!(matches!(
        published(&mut receiver, "the rejecting ack"),
        SdkEvent::Message(MessageEvent::SendAck { .. })
    ));
    match published(&mut receiver, "send failed") {
        SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id,
            reason,
            error,
        }) => {
            assert_eq!(client_msg_id, "client-card");
            assert_eq!(reason, "only members can share this card");
            assert_eq!(error.machine_reason, "EXAMPLE_POLICY_REJECTED");
            assert_eq!(error.code, "PERMISSION_DENIED");
            assert_eq!(error.message, "only members can share this card");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn recover_pending_for_current_user_publishes_orphan_failures() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message_store = Arc::new(SqliteMessageRepo::new(pool.clone()));

    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.server_id = "orphan-1".to_string();
    message.client_msg_id = "orphan-1".to_string();
    message.conversation_id = "conv-1".to_string();
    message.sender_id = "u1".to_string();
    message.local_state.sending = true;
    message.local_state.is_local = true;
    message_store.save_batch(&[message]).await.unwrap();
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: message_store.clone(),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store,
        sender: dummy_sender(),
        message_store,
        current_user_id,
        bus: bus.clone(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    });

    let affected = queue.resume(true).await.unwrap();
    assert_eq!(affected, vec!["orphan-1".to_string()]);

    let event = published(&mut receiver, "orphan send failed");
    match event {
        SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id,
            reason,
            error,
        }) => {
            assert_eq!(client_msg_id, "orphan-1");
            assert!(reason.contains("orphan"));
            assert_eq!(error.code, "MESSAGE_SEND_FAILED");
            assert_eq!(error.machine_reason, "");
            assert_eq!(error.message, reason);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

/// 同一毫秒里连发：入队时刻严格递增，待发按入队先后排（不按随机的 client_msg_id）。
/// 重启（新队列、同一份持久化待发）后新入队的仍排在旧条目之后，哪怕旧条目的入队时刻比现在还晚。
#[tokio::test]
async fn the_enqueue_clock_is_strictly_increasing_and_survives_a_restart() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let pending_store = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let message = |client_msg_id: &str| {
        let mut message = IMMessage::new(flare_proto::common::Message::default());
        message.client_msg_id = client_msg_id.to_string();
        message.conversation_id = "conv-1".to_string();
        message.sender_id = "u1".to_string();
        message
    };
    // 上一次运行留下的待发，入队时刻比现在晚一分钟（例如设备时钟之后被往回调了）。
    let ahead = crate::runtime::executor::now_millis() + 60_000;
    pending_store
        .push(PendingSendVo {
            client_msg_id: "persisted".to_string(),
            conversation_id: "conv-1".to_string(),
            message: message("persisted"),
            enqueued_at_ms: ahead,
        })
        .await
        .unwrap();
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: Arc::new(SqliteMessageRepo::new(pool.clone())),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender: dummy_sender(),
        message_store: Arc::new(SqliteMessageRepo::new(pool.clone())),
        current_user_id: Arc::new(RwLock::new("u1".to_string())),
        bus: EventBus::new(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(1),
        metrics: MetricsRecorder::disabled(),
        start_paused: true,
    });
    // 倒着起名：按 client_msg_id 排就会整个反过来。
    let sent: Vec<String> = (0..20)
        .map(|index| format!("client-{:02}", 19 - index))
        .collect();
    for client_msg_id in &sent {
        queue.enqueue(message(client_msg_id)).await.unwrap();
    }
    handled(&queue).await;

    let rows = pending_store.list_oldest_excluding(&[], 100).await.unwrap();
    let ids: Vec<&str> = rows.iter().map(|row| row.client_msg_id.as_str()).collect();
    let mut expected = vec!["persisted"];
    expected.extend(sent.iter().map(String::as_str));
    assert_eq!(ids, expected);
    assert!(
        rows.windows(2)
            .all(|pair| pair[0].enqueued_at_ms < pair[1].enqueued_at_ms),
        "enqueue times strictly increase: {:?}",
        rows.iter()
            .map(|row| row.enqueued_at_ms)
            .collect::<Vec<_>>()
    );
    assert_eq!(rows[1].enqueued_at_ms, ahead + 1);
}
