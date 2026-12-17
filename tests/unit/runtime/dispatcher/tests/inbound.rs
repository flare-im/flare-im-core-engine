use super::*;

#[tokio::test]
async fn message_push_does_not_publish_a_failed_commit() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: Arc::new(MemoryMessageStore::failing()),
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
        media_cache_invalidation: None,
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: None,
        user_profiles_writer: None,
        extension_records: None,
    };
    let notification_pipeline =
        test_notification_pipeline_with_deduper(bus.clone(), message_deduper.clone());
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores),
        current_user_id,
        deduper,
        notification_pipeline,
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::MessagePush(
            flare_im_core_protocol::common::MessagePush {
                messages: vec![flare_im_core_protocol::common::Message {
                    server_id: "server-fail-1".to_string(),
                    client_msg_id: "client-fail-1".to_string(),
                    conversation_id: "conv-1".to_string(),
                    sender_id: "u2".to_string(),
                    conversation_seq: 7,
                    ..Default::default()
                }],
                notifications: Vec::new(),
            },
        ))
        .await
        .unwrap();

    while let Ok(event) = receiver.try_recv() {
        assert!(
            !matches!(
                event,
                SdkEvent::Message(
                    MessageEvent::Received { .. } | MessageEvent::ReceivedBatch { .. }
                )
            ),
            "failed commits must not publish a timeline message"
        );
    }
}

#[tokio::test]
async fn concurrent_message_push_dispatch_is_lossless_for_slow_subscriber() {
    const TASKS: usize = 8;
    const PER_TASK: usize = 250;
    const TOTAL: usize = TASKS * PER_TASK;

    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let message_store = Arc::new(MemoryMessageStore::new());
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
        media_cache_invalidation: None,
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: None,
        user_profiles_writer: None,
        extension_records: None,
    };
    let dispatcher = Arc::new(Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores.clone()),
        current_user_id,
        EventDeduper::new(Some(TOTAL * 2)),
        test_notification_pipeline(bus.clone()),
        MetricsRecorder::disabled(),
    ));

    let mut tasks = Vec::with_capacity(TASKS);
    for task_id in 0..TASKS {
        let dispatcher = dispatcher.clone();
        tasks.push(tokio::spawn(async move {
            let mut messages = Vec::with_capacity(PER_TASK);
            for index in 0..PER_TASK {
                let seq = (task_id * PER_TASK + index + 1) as u64;
                messages.push(flare_im_core_protocol::common::Message {
                    server_id: format!("server-{seq}"),
                    client_msg_id: format!("client-{seq}"),
                    conversation_id: format!("conv-{}", task_id % 4),
                    sender_id: "u2".to_string(),
                    conversation_seq: seq,
                    message_type: flare_im_core_protocol::common::MessageType::Text as i32,
                    ..Default::default()
                });
            }
            dispatcher
                .dispatch(DownlinkPayload::MessagePush(
                    flare_im_core_protocol::common::MessagePush {
                        messages,
                        notifications: Vec::new(),
                    },
                ))
                .await
                .expect("message push dispatch");
        }));
    }

    for task in tasks {
        task.await.expect("dispatch task panicked");
    }

    let mut received_server_ids = std::collections::HashSet::with_capacity(TOTAL);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while received_server_ids.len() < TOTAL {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out after receiving {} of {TOTAL} messages",
            received_server_ids.len()
        );
        match timeout(remaining.min(Duration::from_millis(100)), receiver.recv()).await {
            Ok(Ok(SdkEvent::Message(MessageEvent::Received { message }))) => {
                assert!(
                    received_server_ids.insert(message.server_id.clone()),
                    "duplicate received message {}",
                    message.server_id
                );
            }
            Ok(Ok(SdkEvent::Message(MessageEvent::ReceivedBatch { messages }))) => {
                for message in messages {
                    assert!(
                        received_server_ids.insert(message.server_id.clone()),
                        "duplicate received message {}",
                        message.server_id
                    );
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(error)) => panic!("event receiver closed: {error:?}"),
            Err(_) => {}
        }
    }

    assert_eq!(
        message_store.data.read().await.len(),
        TOTAL,
        "all dispatched messages should be persisted exactly once"
    );
}

#[tokio::test]
async fn persist_worker_publishes_after_message_and_conversation_commit() {
    // A2 win#2：装载 worker 后，持久化由后台串行 worker 完成（最终一致），dispatch 不再内联 await 落盘。
    let bus = EventBus::new();
    let mut events = bus.subscribe_raw();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let message_store = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: message_store.clone(),
        conversations: conversations.clone(),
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
        media_cache_invalidation: None,
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: None,
        user_profiles_writer: None,
        extension_records: None,
    };
    let notification_pipeline =
        test_notification_pipeline_with_deduper(bus.clone(), message_deduper.clone());
    let dispatcher = Arc::new(Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores),
        current_user_id,
        deduper,
        notification_pipeline,
        MetricsRecorder::disabled(),
    ));
    dispatcher.start_persist_worker();

    dispatcher
        .dispatch(DownlinkPayload::MessagePush(
            flare_im_core_protocol::common::MessagePush {
                messages: vec![flare_im_core_protocol::common::Message {
                    server_id: "server-worker-1".to_string(),
                    client_msg_id: "client-worker-1".to_string(),
                    conversation_id: "conv-1".to_string(),
                    sender_id: "u2".to_string(),
                    conversation_seq: 5,
                    ..Default::default()
                }],
                notifications: Vec::new(),
            },
        ))
        .await
        .unwrap();

    timeout(Duration::from_secs(2), async {
        while let Ok(event) = events.recv().await {
            if matches!(event, SdkEvent::Message(MessageEvent::ReceivedBatch { messages })
                if messages.iter().any(|message| message.server_id == "server-worker-1"))
            {
                return;
            }
        }
        panic!("event receiver closed before the committed batch");
    })
    .await
    .expect("worker must publish the committed batch");
    assert!(
        message_store
            .get("server-worker-1")
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        conversations.get("conv-1").await.unwrap().unwrap().max_seq,
        5
    );
}

/// A2 win#2 压测:启动 worker 后并发投递(超过 channel 容量 → 触发背压),
/// 断言**零丢失**(全部经后台串行 worker 落盘)、无死锁。
#[tokio::test]
async fn persist_worker_under_concurrent_dispatch_loses_nothing() {
    const TASKS: usize = 8;
    const PER_TASK: usize = 40; // 8×40=320 > 持久化 channel 容量 256 → 必经背压
    let total = TASKS * PER_TASK;

    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(2048));
    let message_deduper = MessageDeduper::new(Some(2048));
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let message_store = Arc::new(MemoryMessageStore::new());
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
        media_cache_invalidation: None,
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: None,
        user_profiles_writer: None,
        extension_records: None,
    };
    let notification_pipeline =
        test_notification_pipeline_with_deduper(bus.clone(), message_deduper.clone());
    let dispatcher = Arc::new(Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores),
        current_user_id,
        deduper,
        notification_pipeline,
        MetricsRecorder::disabled(),
    ));
    dispatcher.start_persist_worker();

    let mut handles = Vec::with_capacity(TASKS);
    for t in 0..TASKS {
        let d = dispatcher.clone();
        handles.push(tokio::spawn(async move {
            for i in 0..PER_TASK {
                d.dispatch(DownlinkPayload::MessagePush(
                    flare_im_core_protocol::common::MessagePush {
                        messages: vec![flare_im_core_protocol::common::Message {
                            server_id: format!("srv-{t}-{i}"),
                            client_msg_id: format!("cli-{t}-{i}"),
                            conversation_id: format!("conv-{t}"),
                            sender_id: "u2".to_string(),
                            conversation_seq: (i as u64) + 1,
                            ..Default::default()
                        }],
                        notifications: Vec::new(),
                    },
                ))
                .await
                .unwrap();
            }
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    // 持久化经后台 worker 异步完成 → 最终一致轮询:全部落盘、零丢失。
    let start = tokio::time::Instant::now();
    loop {
        let n = message_store.data.read().await.len();
        if n >= total {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "persist worker lost messages under concurrency: {n}/{total}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        message_store.data.read().await.len(),
        total,
        "all concurrently dispatched messages must be persisted exactly once via the worker"
    );
}
