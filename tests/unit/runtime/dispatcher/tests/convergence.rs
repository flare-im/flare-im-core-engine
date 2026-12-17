use super::*;

#[tokio::test]
async fn realtime_and_sync_replay_share_event_deduper() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let deduper = EventDeduper::new(Some(64));
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let message_store = Arc::new(MemoryMessageStore::new());
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: message_store,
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
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores.clone()),
        current_user_id,
        deduper.clone(),
        test_notification_pipeline(bus.clone()),
        MetricsRecorder::disabled(),
    );
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        test_notification_pipeline(bus.clone()),
    );

    let mut event = flare_im_core_protocol::common::Event::default();
    event.event_id = "evt-delete-1".to_string();
    event.conversation_id = "conv-1".to_string();
    event.payload = Some(flare_im_core_protocol::common::event::Payload::Delete(
        MessageDeleteEvent {
            server_msg_id: "server-1".to_string(),
            scope: Some(2),
            ..Default::default()
        },
    ));

    dispatcher
        .dispatch(DownlinkPayload::Event(event.clone()))
        .await
        .unwrap();
    sync_apply.apply_critical_events("u1", &[event]).await;

    let mut deleted_count = 0usize;
    let start = tokio::time::Instant::now();
    while start.elapsed() < Duration::from_millis(200) {
        match timeout(Duration::from_millis(30), receiver.recv()).await {
            Ok(Ok(SdkEvent::Message(MessageEvent::Deleted { event, .. }))) => {
                assert_eq!(event.server_msg_id, "server-1");
                deleted_count += 1;
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }

    assert_eq!(
        deleted_count, 1,
        "duplicate replay should not emit second Deleted event"
    );
}

#[tokio::test]
async fn realtime_and_sync_message_replay_share_message_deduper() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: Arc::new(MemoryMessageStore::new()),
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
        Some(stores.clone()),
        current_user_id,
        deduper.clone(),
        notification_pipeline.clone(),
        MetricsRecorder::disabled(),
    );
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        notification_pipeline,
    );

    let proto_message = flare_im_core_protocol::common::Message {
        server_id: "server-msg-1".to_string(),
        client_msg_id: "client-msg-1".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 10,
        ..Default::default()
    };

    dispatcher
        .dispatch(DownlinkPayload::MessagePush(
            flare_im_core_protocol::common::MessagePush {
                messages: vec![proto_message.clone()],
                notifications: Vec::new(),
            },
        ))
        .await
        .unwrap();

    sync_apply
        .apply_single_conversation_page(
            "conv-1",
            "u1",
            0,
            &crate::domain::sync::SyncPage::from(
                &flare_im_core_protocol::common::SingleConversationSyncRes {
                    conversation_id: "conv-1".to_string(),
                    items: vec![flare_im_core_protocol::common::SyncSliceItem {
                        conversation_seq: 10,
                        created_at: 0,
                        payload: Some(
                            flare_im_core_protocol::common::sync_slice_item::Payload::Message(
                                proto_message.clone(),
                            ),
                        ),
                    }],
                    max_conversation_seq: 10,
                    next_cursor: String::new(),
                    has_more: false,
                    hints: None,
                    stale: None,
                },
            ),
            crate::domain::notification::port::InboundDelivery::CatchUp,
        )
        .await
        .unwrap();

    let mut received_count = 0usize;
    let start = tokio::time::Instant::now();
    while start.elapsed() < Duration::from_millis(200) {
        match timeout(Duration::from_millis(30), receiver.recv()).await {
            Ok(Ok(SdkEvent::Message(MessageEvent::Received { message }))) => {
                assert_eq!(message.server_id, "server-msg-1");
                received_count += 1;
            }
            Ok(Ok(SdkEvent::Message(MessageEvent::ReceivedBatch { messages }))) => {
                for message in messages {
                    assert_eq!(message.server_id, "server-msg-1");
                    received_count += 1;
                }
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }

    assert_eq!(
        received_count, 1,
        "duplicate replay should not emit second Received event"
    );
}

#[tokio::test]
async fn sync_page_cursor_stops_before_failed_event_seq() {
    // I1 游标-落盘顺序契约：应用失败（保留重放机会）的事件必须留在游标之外——
    // 游标停在失败事件前的连续位点并报告 seq 缺口，由既有补拉重放；
    // 若把解码 seq 直接计入游标，失败事件会被游标越过而永久丢失。
    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: Arc::new(MemoryMessageStore::new()),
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
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        notification_pipeline,
    );

    let message_at = |seq: u64| flare_im_core_protocol::common::Message {
        server_id: format!("server-msg-{seq}"),
        client_msg_id: format!("client-msg-{seq}"),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: seq,
        ..Default::default()
    };
    // 编辑事件缺 new_content → applier 确定性返回「暂不可应用，保留重放」。
    let failing_edit = Event {
        conversation_id: "conv-1".to_string(),
        conversation_seq: 2,
        r#type: 3, // EVENT_MESSAGE_EDIT
        payload: Some(ProtoEventPayload::Edit(
            flare_im_core_protocol::common::MessageEditEvent {
                server_msg_id: "missing-msg".to_string(),
                new_content: None,
                ..Default::default()
            },
        )),
        ..Default::default()
    };
    let item = |seq: u64, payload: flare_im_core_protocol::common::sync_slice_item::Payload| {
        flare_im_core_protocol::common::SyncSliceItem {
            conversation_seq: seq,
            created_at: 0,
            payload: Some(payload),
        }
    };

    let applied = sync_apply
        .apply_single_conversation_page(
            "conv-1",
            "u1",
            0,
            &crate::domain::sync::SyncPage::from(
                &flare_im_core_protocol::common::SingleConversationSyncRes {
                    conversation_id: "conv-1".to_string(),
                    items: vec![
                        item(
                            1,
                            flare_im_core_protocol::common::sync_slice_item::Payload::Message(
                                message_at(1),
                            ),
                        ),
                        item(
                            2,
                            flare_im_core_protocol::common::sync_slice_item::Payload::Event(
                                failing_edit,
                            ),
                        ),
                        item(
                            3,
                            flare_im_core_protocol::common::sync_slice_item::Payload::Message(
                                message_at(3),
                            ),
                        ),
                    ],
                    max_conversation_seq: 3,
                    next_cursor: String::new(),
                    has_more: false,
                    hints: None,
                    stale: None,
                },
            ),
            crate::domain::notification::port::InboundDelivery::CatchUp,
        )
        .await
        .unwrap();

    assert_eq!(
        applied.max_seq, 1,
        "cursor must stop at the contiguous point before the failed event"
    );
    assert!(applied.has_seq_gap, "failed event must surface as seq gap");
    assert!(
        applied.has_more,
        "seq gap must force another pull so the event can be replayed"
    );
}

#[tokio::test]
async fn clamped_cursor_save_proves_only_window_above_prior_cursor() {
    // floor 有界连续性：旧游标(5)之下的历史缺失（快照建立/本地清空）不阻塞推进——
    // 只需证明 (5, 8] 窗口连续。旧实现从 0 证明 → 恒钳 0 → 静默跳过，游标永久卡死。
    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let message_store = Arc::new(MemoryMessageStore::new());
    let cursor_store = Arc::new(crate::infrastructure::persistence::MemorySyncCursorStore::new());
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: message_store.clone(),
        conversations: Arc::new(MemoryConversationStore::new()),
        conversation_participants: None,
        cursors: cursor_store.clone(),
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
    let projection = crate::application::commands::ConversationProjectionApplier::new(
        stores.store_ports(),
        bus.clone(),
    );
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        notification_pipeline,
    );

    // 旧游标 5（例如快照切换建立），本地只有 6..=8，1..=4 缺失。
    cursor_store
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "u1".to_string(),
            conversation_id: "conv-w".to_string(),
            last_seq: 5,
            synced_at: 1,
        })
        .await
        .unwrap();
    for seq in 6..=8u64 {
        let mut message = IMMessage::try_from(flare_im_core_protocol::common::Message {
            server_id: format!("m-{seq}"),
            client_msg_id: format!("c-{seq}"),
            conversation_id: "conv-w".to_string(),
            sender_id: "u2".to_string(),
            conversation_seq: seq,
            ..Default::default()
        })
        .unwrap();
        message.conversation_seq = seq;
        message_store
            .save_batch(std::slice::from_ref(&message))
            .await
            .unwrap();
        projection
            .apply_synced_messages(&[message], "u1")
            .await
            .unwrap();
    }

    sync_apply
        .save_cursor_with_remote("u1", "conv-w", 8, &[], |_, _, _| async { Ok(()) })
        .await
        .unwrap();

    let saved = cursor_store
        .get_conversation_cursor("u1", "conv-w")
        .await
        .unwrap()
        .expect("cursor must exist");
    assert_eq!(
        saved.last_seq, 8,
        "window (5,8] is contiguous locally; missing 1..=4 below the proven floor must not block"
    );
}

#[tokio::test]
async fn cursor_advances_past_seqs_the_server_proved_have_no_message() {
    // 服务端对「已提交但没有消息行」的 seq 会下发 tombstone/skip 占位，页面据此把它们
    // 计入已覆盖位点。存游标时若只按本地消息行重算连续性，这些 seq 永远补不齐 ——
    // 游标卡在缺口前，每轮同步拉回同一页，实时消息也就永远物化不了。
    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let cursor_store = Arc::new(crate::infrastructure::persistence::MemorySyncCursorStore::new());
    let message_store = Arc::new(MemoryMessageStore::new());
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: message_store.clone(),
        conversations: Arc::new(MemoryConversationStore::new()),
        conversation_participants: None,
        cursors: cursor_store.clone(),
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
    let projection = crate::application::commands::ConversationProjectionApplier::new(
        stores.store_ports(),
        bus.clone(),
    );
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        notification_pipeline,
    );

    cursor_store
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "u1".to_string(),
            conversation_id: "conv-gap".to_string(),
            last_seq: 12,
            synced_at: 1,
        })
        .await
        .unwrap();
    // 真实现场：seq 13..=21 全被非消息事件吃掉，只有 22 是消息。
    let mut message = IMMessage::try_from(flare_im_core_protocol::common::Message {
        server_id: "m-22".to_string(),
        client_msg_id: "c-22".to_string(),
        conversation_id: "conv-gap".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 22,
        ..Default::default()
    })
    .unwrap();
    message.conversation_seq = 22;
    message_store
        .save_batch(std::slice::from_ref(&message))
        .await
        .unwrap();
    projection
        .apply_synced_messages(&[message], "u1")
        .await
        .unwrap();

    let proven_absent: Vec<u64> = (13..=21).collect();
    sync_apply
        .save_cursor_with_remote("u1", "conv-gap", 22, &proven_absent, |_, _, _| async {
            Ok(())
        })
        .await
        .unwrap();

    let saved = cursor_store
        .get_conversation_cursor("u1", "conv-gap")
        .await
        .unwrap()
        .expect("cursor must exist");
    assert_eq!(
        saved.last_seq, 22,
        "服务端已证明 13..=21 没有消息，游标必须越过它们，否则同步永远原地打转"
    );
}

#[tokio::test]
async fn cursor_still_stops_at_messages_that_failed_to_persist() {
    // 反向锁死 I1：没有服务端证明的缺口（消息该落库却没落）仍然必须挡住游标。
    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let cursor_store = Arc::new(crate::infrastructure::persistence::MemorySyncCursorStore::new());
    let message_store = Arc::new(MemoryMessageStore::new());
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: message_store.clone(),
        conversations: Arc::new(MemoryConversationStore::new()),
        conversation_participants: None,
        cursors: cursor_store.clone(),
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
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        notification_pipeline,
    );

    cursor_store
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "u1".to_string(),
            conversation_id: "conv-hole".to_string(),
            last_seq: 12,
            synced_at: 1,
        })
        .await
        .unwrap();
    let mut message = IMMessage::try_from(flare_im_core_protocol::common::Message {
        server_id: "m-15".to_string(),
        client_msg_id: "c-15".to_string(),
        conversation_id: "conv-hole".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 15,
        ..Default::default()
    })
    .unwrap();
    message.conversation_seq = 15;
    message_store.save_batch(&[message]).await.unwrap();

    // 只证明了 13，14 仍是未知缺口。
    sync_apply
        .save_cursor_with_remote("u1", "conv-hole", 15, &[13], |_, _, _| async { Ok(()) })
        .await
        .unwrap();

    let saved = cursor_store
        .get_conversation_cursor("u1", "conv-hole")
        .await
        .unwrap()
        .expect("cursor must exist");
    assert_eq!(
        saved.last_seq, 13,
        "14 既没有消息行也没有服务端证明，游标不能越过去"
    );
}

#[tokio::test]
async fn watermark_cursor_save_persists_pseudo_keys_that_clamped_save_skips() {
    // 伪 key（critical_event:*/__conversations__ 水位）与快照建立型游标没有本地连续消息，
    // 钳制保存会把它们清零静默跳过 → 必须走无钳制的 watermark 保存。此测试钉死两条路径的分工。
    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
    let cursor_store = Arc::new(crate::infrastructure::persistence::MemorySyncCursorStore::new());
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: Arc::new(MemoryMessageStore::new()),
        conversations: Arc::new(MemoryConversationStore::new()),
        conversation_participants: None,
        cursors: cursor_store.clone(),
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
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        notification_pipeline,
    );

    // 钳制保存：伪 key 无消息行 → 连续位点 0 → 静默跳过（这是它的既定语义）。
    sync_apply
        .save_cursor_with_remote("u1", "critical_event:c1", 7, &[], |_, _, _| async {
            Ok(())
        })
        .await
        .unwrap();
    assert!(
        cursor_store
            .get_conversation_cursor("u1", "critical_event:c1")
            .await
            .unwrap()
            .is_none(),
        "clamped save must skip pseudo keys (documented behavior)"
    );

    // 水位保存：必须持久化。
    sync_apply
        .save_watermark_with_remote("u1", "critical_event:c1", 7, |_, _, _| async { Ok(()) })
        .await
        .unwrap();
    let saved = cursor_store
        .get_conversation_cursor("u1", "critical_event:c1")
        .await
        .unwrap()
        .expect("watermark save must persist pseudo-key cursors");
    assert_eq!(saved.last_seq, 7);
}

#[tokio::test]
async fn snapshot_row_apply_persists_messages_and_returns_cutover_seq() {
    // I2 gap-too-large：快照行应用=消息落库 + 返回快照水位；游标由调用方在落库后推进（I1 契约）。
    let bus = EventBus::new();
    let deduper = EventDeduper::new(Some(64));
    let message_deduper = MessageDeduper::new(Some(64));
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
    let sync_apply = SyncApplyUseCase::new(
        &crate::runtime::executor::PlatformClock,
        crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
        stores.store_ports(),
        bus.clone(),
        deduper,
        notification_pipeline,
    );

    let row = flare_im_core_protocol::common::SnapshotConversationRow {
        conversation_id: "conv-1".to_string(),
        messages: vec![flare_im_core_protocol::common::Message {
            server_id: "snap-msg-9".to_string(),
            client_msg_id: "snap-client-9".to_string(),
            conversation_id: "conv-1".to_string(),
            sender_id: "u2".to_string(),
            conversation_seq: 9,
            ..Default::default()
        }],
        last_conversation_seq: 9,
        last_message_at: 0,
        unread_count: 1,
        last_read_seq: 8,
        summary: None,
    };

    let cutover_seq = sync_apply
        .apply_snapshot_row("u1", row.into())
        .await
        .unwrap();

    assert_eq!(cutover_seq, 9, "cutover seq must be the snapshot watermark");
    let persisted = message_store.get("snap-msg-9").await.unwrap();
    assert!(
        persisted.is_some(),
        "snapshot messages must be durably persisted before cursor advance"
    );
}
