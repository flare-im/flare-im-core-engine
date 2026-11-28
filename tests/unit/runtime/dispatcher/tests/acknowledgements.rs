use super::*;

#[tokio::test]
async fn send_ack_is_published_once_when_reliable_queue_enabled() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pending_store = Arc::new(crate::infrastructure::persistence::MemoryPendingSendStore::new());
    let message_store =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    let sender = Arc::new(PacketSender::new(Arc::new(Mutex::new(None))));
    let reliable_queue = Arc::new(ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: Arc::new(
            crate::infrastructure::persistence::memory_im::MemoryOutgoingStore::new(
                message_store.clone(),
                pending_store.clone(),
            ),
        ),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store,
        sender,
        message_store,
        current_user_id: current_user_id.clone(),
        bus: bus.clone(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    }));

    let dispatcher = Dispatcher::new(
        bus.clone(),
        Some(reliable_queue.clone()),
        None,
        None,
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus.clone()),
        MetricsRecorder::disabled(),
    );

    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = "client-1".to_string();
    message.conversation_id = "conv-1".to_string();
    message.sender_id = "u1".to_string();
    reliable_queue.enqueue(message).await.unwrap();

    let optimistic = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected optimistic message event")
        .expect("bus closed");
    assert!(matches!(
        optimistic,
        SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
    ));

    tokio::time::sleep(Duration::from_millis(20)).await;

    dispatcher
        .dispatch(DownlinkPayload::SendAck(accepted_ack(
            "client-1", "conv-1", "server-1", 1,
        )))
        .await
        .unwrap();

    let first = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected one send ack event")
        .expect("bus closed");

    match first {
        SdkEvent::Message(MessageEvent::SendAck { ack }) => {
            assert_eq!(ack.client_msg_id, "client-1");
            assert_eq!(accepted_server_msg_id(&ack), Some("server-1"));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let second = timeout(Duration::from_millis(80), receiver.recv()).await;
    assert!(second.is_err(), "send ack should not be published twice");
}

#[tokio::test]
async fn pending_send_requires_a_matching_receipt_or_storage_backed_sync() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pending_store = Arc::new(crate::infrastructure::persistence::MemoryPendingSendStore::new());
    let message_store =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: message_store.clone(),
        conversations: Arc::new(MemoryConversationStore::new()),
        conversation_participants: None,
        cursors: Arc::new(NoopSyncCursorStore),
        timeline_coverage: Arc::new(
            crate::infrastructure::persistence::MemoryTimelineCoverageStore::new(),
        ),
        outgoing: None,
        pending_send_reader: None,
        pending_send_writer: None,
        upload_manifest_store: None,
        media_cache_store: None,
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: None,
        user_profiles_writer: None,
        extension_records: None,
    };
    let sender = Arc::new(PacketSender::new(Arc::new(Mutex::new(None))));
    let reliable_queue = Arc::new(ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: Arc::new(
            crate::infrastructure::persistence::memory_im::MemoryOutgoingStore::new(
                message_store.clone(),
                pending_store.clone(),
            ),
        ),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store.clone(),
        sender,
        message_store: message_store.clone(),
        current_user_id: current_user_id.clone(),
        bus: bus.clone(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    }));

    let dispatcher = Dispatcher::new(
        bus.clone(),
        Some(reliable_queue.clone()),
        None,
        None,
        Some(stores),
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus.clone()),
        MetricsRecorder::disabled(),
    );

    let mut optimistic = IMMessage::new(flare_proto::common::Message::default());
    optimistic.client_msg_id = "client-self-1".to_string();
    optimistic.conversation_id = "conv-1".to_string();
    optimistic.sender_id = "u1".to_string();
    reliable_queue.enqueue(optimistic).await.unwrap();

    // enqueue surfaces the optimistic message via ReceivedBatch (asserted in
    // reliable_queue tests); drain it so the assertions below target the
    // self-echo convergence, not the optimistic insert.
    let enqueue_optimistic = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected optimistic message event")
        .expect("bus closed");
    assert!(matches!(
        enqueue_optimistic,
        SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
    ));

    tokio::time::sleep(Duration::from_millis(20)).await;

    let proto_message = flare_proto::common::Message {
        server_id: "server-self-1".to_string(),
        client_msg_id: "client-self-1".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        conversation_seq: 11,
        ..Default::default()
    };

    dispatcher
        .dispatch(DownlinkPayload::MessagePush(
            flare_proto::common::MessagePush {
                messages: vec![proto_message.clone()],
                notifications: Vec::new(),
            },
        ))
        .await
        .unwrap();

    dispatcher
        .dispatch(DownlinkPayload::SendAck(accepted_ack(
            "client-self-1",
            "other-conversation",
            "foreign-row",
            99,
        )))
        .await
        .unwrap();
    assert!(
        timeout(Duration::from_millis(80), receiver.recv())
            .await
            .is_err()
    );
    assert!(pending_store.get("client-self-1").await.unwrap().is_some());
    assert!(
        message_store
            .get_by_client_msg_id("client-self-1")
            .await
            .unwrap()
            .unwrap()
            .local_state
            .sending
    );

    dispatcher
        .inbound
        .as_ref()
        .unwrap()
        .prepare(
            "u1",
            vec![IMMessage::new(proto_message)],
            crate::application::InboundSource::SyncReplay,
        )
        .await
        .unwrap();

    let first = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected convergence event")
        .expect("bus closed");
    match first {
        SdkEvent::Message(MessageEvent::SendAck { ack }) => {
            assert_eq!(ack.client_msg_id, "client-self-1");
            assert_eq!(accepted_server_msg_id(&ack), Some("server-self-1"));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    assert!(pending_store.get("client-self-1").await.unwrap().is_none());
    let second = timeout(Duration::from_millis(80), receiver.recv()).await;
    assert!(
        second.is_err(),
        "self-sent convergence should suppress Received callback"
    );
}

#[tokio::test]
async fn out_of_order_ack_is_buffered_and_applied_once() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let pending_store = Arc::new(crate::infrastructure::persistence::MemoryPendingSendStore::new());
    let message_store =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    let sender = Arc::new(PacketSender::new(Arc::new(Mutex::new(None))));
    let reliable_queue = Arc::new(ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: Arc::new(
            crate::infrastructure::persistence::memory_im::MemoryOutgoingStore::new(
                message_store.clone(),
                pending_store.clone(),
            ),
        ),
        pending_reader: pending_store.clone(),
        pending_writer: pending_store,
        sender,
        message_store,
        current_user_id: current_user_id.clone(),
        bus: bus.clone(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: MetricsRecorder::disabled(),
        start_paused: false,
    }));
    let dispatcher = Dispatcher::new(
        bus.clone(),
        Some(reliable_queue.clone()),
        None,
        None,
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus.clone()),
        MetricsRecorder::disabled(),
    );

    let mut message1 = IMMessage::new(flare_proto::common::Message::default());
    message1.client_msg_id = "client-1".to_string();
    message1.conversation_id = "conv-1".to_string();
    message1.sender_id = "u1".to_string();

    let mut message2 = IMMessage::new(flare_proto::common::Message::default());
    message2.client_msg_id = "client-2".to_string();
    message2.conversation_id = "conv-1".to_string();
    message2.sender_id = "u1".to_string();

    reliable_queue.enqueue(message1).await.unwrap();
    reliable_queue.enqueue(message2).await.unwrap();

    // Each enqueue surfaces its optimistic message via ReceivedBatch; drain
    // both so the assertions below target the buffered out-of-order acks.
    for _ in 0..2 {
        let optimistic = timeout(Duration::from_millis(200), receiver.recv())
            .await
            .expect("expected optimistic message event")
            .expect("bus closed");
        assert!(matches!(
            optimistic,
            SdkEvent::Message(MessageEvent::ReceivedBatch { .. })
        ));
    }

    tokio::time::sleep(Duration::from_millis(20)).await;

    dispatcher
        .dispatch(DownlinkPayload::SendAck(accepted_ack(
            "client-2", "conv-1", "server-2", 2,
        )))
        .await
        .unwrap();

    dispatcher
        .dispatch(DownlinkPayload::SendAck(accepted_ack(
            "client-1", "conv-1", "server-1", 1,
        )))
        .await
        .unwrap();

    let first = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected first ack event")
        .expect("bus closed");
    let second = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected second ack event")
        .expect("bus closed");

    let mut ack_ids = Vec::new();
    for event in [first, second] {
        match event {
            SdkEvent::Message(MessageEvent::SendAck { ack }) => {
                ack_ids.push(ack.client_msg_id);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
    ack_ids.sort();
    assert_eq!(
        ack_ids,
        vec!["client-1".to_string(), "client-2".to_string()]
    );

    let third = timeout(Duration::from_millis(80), receiver.recv()).await;
    assert!(
        third.is_err(),
        "acks should not be published more than once"
    );
}
