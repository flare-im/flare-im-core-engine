use super::*;

#[test]
fn seq_helpers_ignore_duplicates_and_find_contiguous_tail() {
    assert_eq!(contiguous_message_seq(10, &[11, 11, 12, 13]), 13);
    assert_eq!(contiguous_message_seq(10, &[12, 13]), 10);
    assert_eq!(gap_after_contiguous(11, &[11, 13, 14]), Some(11));
    assert_eq!(gap_after_contiguous(13, &[11, 12, 13]), None);
    assert_eq!(gap_after_contiguous(u64::MAX, &[u64::MAX]), None);
}

fn message_with(sender: &str, seq: u64) -> IMMessage {
    IMMessage::try_from(flare_im_core_protocol::common::Message {
        sender_id: sender.to_string(),
        conversation_seq: seq,
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn detects_outgoing_message_that_got_a_regressed_seq() {
    // 本端(u1)发出的消息拿到 seq=8/9，但会话已同步到高水位 76 → 回退，应被检出。
    let batch = vec![message_with("u1", 8), message_with("u1", 9)];
    assert_eq!(
        detect_outgoing_seq_regressions(&batch, "u1", 76),
        vec![8, 9]
    );
}

#[test]
fn ignores_incoming_and_forward_progress_and_missing_baseline() {
    // 对端(u2)的历史消息即使 seq 低也不算本端回退（只测本端新发）。
    let incoming_only = vec![message_with("u2", 8), message_with("u2", 9)];
    assert!(detect_outgoing_seq_regressions(&incoming_only, "u1", 76).is_empty());
    // 本端消息拿到更高 seq（正常前进）→ 不报。
    let forward = vec![message_with("u1", 77), message_with("u1", 78)];
    assert!(detect_outgoing_seq_regressions(&forward, "u1", 76).is_empty());
    // 无高水位基线(0) 或无 user → 不误报。
    assert!(detect_outgoing_seq_regressions(&[message_with("u1", 8)], "u1", 0).is_empty());
    assert!(detect_outgoing_seq_regressions(&[message_with("u1", 8)], "", 76).is_empty());
    // seq==high_water 边界视为回退（撞号，见观测数据 seq=9 撞旧消息）。
    assert_eq!(
        detect_outgoing_seq_regressions(&[message_with("u1", 76)], "u1", 76),
        vec![76]
    );
}

// ---- TEST-1: 生成式属性测试(seq-gap 辅助函数 = 游标推进/补拉正确性的支点)----
// 用确定性 LCG 造大量乱序+重复+空洞的输入,断言结构性不变量(独立于实现,非镜像)。

struct Lcg(u64);
impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next_u64() % n }
    }
}

/// 小值域 → 强制出现空洞/重复/0;含 0 以覆盖「0 非真实 seq」的过滤。
fn gen_seqs(rng: &mut Lcg) -> Vec<u64> {
    let len = rng.below(12) as usize;
    let span = 1 + rng.below(10);
    (0..len).map(|_| rng.below(span + 1)).collect()
}

#[test]
fn prop_max_contiguous_seq_is_the_maximal_present_run_from_known() {
    let mut rng = Lcg(0x1234_5678_9abc_def0);
    for _ in 0..4000 {
        let mut seqs = gen_seqs(&mut rng);
        seqs.sort_unstable();
        let known = rng.below(8);
        let set: std::collections::BTreeSet<u64> = seqs.iter().copied().collect();

        let m = contiguous_message_seq(known, &seqs);
        assert!(
            m >= known,
            "result below known: m={m} known={known} seqs={seqs:?}"
        );
        // (known, m] 全部在集合内(运行确实连续且都存在)。
        for i in (known + 1)..=m {
            assert!(
                set.contains(&i),
                "hole inside run at {i}: m={m} known={known} seqs={seqs:?}"
            );
        }
        // 运行停在第一个缺口:m+1 不在集合。
        assert!(
            !set.contains(&(m + 1)),
            "run must stop at first hole but m+1 present: m={m} known={known} seqs={seqs:?}"
        );
    }
}

#[test]
fn prop_first_gap_after_is_contiguous_tail_iff_data_beyond_hole() {
    let mut rng = Lcg(0xdead_beef_cafe_babe);
    for _ in 0..4000 {
        let mut seqs = gen_seqs(&mut rng);
        seqs.sort_unstable();
        let known = rng.below(8);
        let set: std::collections::BTreeSet<u64> = seqs.iter().copied().collect();
        let m = contiguous_message_seq(known, &seqs);
        let has_later = set.iter().any(|s| *s > m + 1);

        match gap_after_contiguous(m, &seqs) {
            Some(g) => {
                assert_eq!(
                    g, m,
                    "gap-after must equal the contiguous tail; seqs={seqs:?}"
                );
                assert!(
                    has_later,
                    "Some(gap) requires data beyond the hole; seqs={seqs:?}"
                );
            }
            None => assert!(
                !has_later,
                "None requires no data beyond the hole; seqs={seqs:?}"
            ),
        }
    }
}

#[test]
fn prop_first_internal_gap_from_matches_independent_reference() {
    let mut rng = Lcg(0x0f0f_0f0f_1357_9bdf);
    for _ in 0..4000 {
        let mut seqs = gen_seqs(&mut rng);
        let base = rng.below(8);
        // 0 非真实 seq，参考只考虑 >= base 的已分配序号。
        let mut t: Vec<u64> = seqs
            .iter()
            .copied()
            .filter(|s| *s >= base && *s > 0)
            .collect();
        t.sort_unstable();
        t.dedup();
        let expected = t.windows(2).find(|w| w[1] > w[0] + 1).map(|w| w[0]);
        seqs.sort_unstable();
        assert_eq!(
            first_internal_gap_after_from(base, &seqs),
            expected,
            "base={base} seqs={seqs:?} t={t:?}"
        );
    }
}

#[test]
fn prop_seq_repair_backoff_is_monotonic_bounded_and_formula() {
    use super::super::{SEQ_REPAIR_BASE_BACKOFF_MS, SEQ_REPAIR_MAX_BACKOFF_MS};
    let mut prev = 0u64;
    for attempt in 0..40u32 {
        let b = seq_repair_backoff_ms(attempt);
        assert!(
            b >= SEQ_REPAIR_BASE_BACKOFF_MS,
            "below base at {attempt}: {b}"
        );
        assert!(
            b <= SEQ_REPAIR_MAX_BACKOFF_MS,
            "above cap at {attempt}: {b}"
        );
        assert!(
            b >= prev,
            "must be non-decreasing: at {attempt} {b} < {prev}"
        );
        prev = b;
    }
    assert_eq!(seq_repair_backoff_ms(0), SEQ_REPAIR_BASE_BACKOFF_MS);
    assert_eq!(seq_repair_backoff_ms(1), SEQ_REPAIR_BASE_BACKOFF_MS);
    assert_eq!(seq_repair_backoff_ms(2), SEQ_REPAIR_BASE_BACKOFF_MS * 2);
    assert_eq!(seq_repair_backoff_ms(100), SEQ_REPAIR_MAX_BACKOFF_MS);
}

#[test]
fn waterline_ping_matches_control_type_or_kind_attribute() {
    assert!(is_waterline_ping("sync.waterline", &HashMap::new()));
    assert!(is_waterline_ping(
        "custom",
        &HashMap::from([(
            WATERLINE_ATTR_KIND.to_string(),
            "conversation.waterline".to_string()
        )])
    ));
    assert!(!is_waterline_ping("typing", &HashMap::new()));
}

#[test]
fn waterline_attributes_parse_conversation_and_seq() {
    let attrs = HashMap::from([
        (
            WATERLINE_ATTR_CONVERSATION_ID_CAMEL.to_string(),
            " c1 ".to_string(),
        ),
        (WATERLINE_ATTR_MAX_SEQ_CAMEL.to_string(), "42".to_string()),
    ]);
    assert_eq!(
        attr_non_empty(&attrs, WATERLINE_ATTR_CONVERSATION_ID_CAMEL),
        Some("c1")
    );
    assert_eq!(attr_u64(&attrs, WATERLINE_ATTR_MAX_SEQ_CAMEL), Some(42));
}

#[tokio::test]
async fn empty_event_envelope_waterline_triggers_message_sync() {
    let bus = EventBus::new();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        Some(sync.clone()),
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::EventEnvelope(EventEnvelope {
            conversation_id: "conversation-1".to_string(),
            max_conversation_seq: 2,
            ..Default::default()
        }))
        .await
        .unwrap();

    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("event envelope waterline should trigger message sync");
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conversation-1".to_string()]
    );
}

#[tokio::test]
async fn event_envelope_messages_publish_one_batch() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        None,
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::EventEnvelope(EventEnvelope {
            conversation_id: "conversation-1".to_string(),
            max_conversation_seq: 2,
            events: vec![
                Event {
                    event_id: "event-1".to_string(),
                    conversation_id: "conversation-1".to_string(),
                    conversation_seq: 1,
                    payload: Some(ProtoEventPayload::Message(
                        flare_im_core_protocol::common::Message {
                            server_id: "server-1".to_string(),
                            client_msg_id: "client-1".to_string(),
                            conversation_id: "conversation-1".to_string(),
                            sender_id: "u2".to_string(),
                            conversation_seq: 1,
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                },
                Event {
                    event_id: "event-2".to_string(),
                    conversation_id: "conversation-1".to_string(),
                    conversation_seq: 2,
                    payload: Some(ProtoEventPayload::Message(
                        flare_im_core_protocol::common::Message {
                            server_id: "server-2".to_string(),
                            client_msg_id: "client-2".to_string(),
                            conversation_id: "conversation-1".to_string(),
                            sender_id: "u2".to_string(),
                            conversation_seq: 2,
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }))
        .await
        .unwrap();

    match timeout(Duration::from_millis(200), receiver.recv()).await {
        Ok(Ok(SdkEvent::Message(MessageEvent::ReceivedBatch { messages }))) => {
            let server_ids = messages
                .iter()
                .map(|message| message.server_id.as_str())
                .collect::<Vec<_>>();
            assert_eq!(server_ids, vec!["server-1", "server-2"]);
        }
        other => panic!("expected one ReceivedBatch from event envelope, got {other:?}"),
    }

    let stray_single = timeout(Duration::from_millis(80), receiver.recv()).await;
    assert!(
        stray_single.is_err(),
        "event envelope message batch must not replay per-message callbacks"
    );
}

#[tokio::test]
async fn standalone_event_waterline_triggers_message_sync() {
    let bus = EventBus::new();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        Some(sync.clone()),
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::Event(Event {
            conversation_id: "conversation-1".to_string(),
            conversation_seq: 101,
            ..Default::default()
        }))
        .await
        .unwrap();

    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("standalone event waterline should trigger message sync");
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conversation-1".to_string()]
    );
}

/// 回归夹具：本地已有 conv 的消息 seq=1..=`local_max`、游标停在 `cursor`。
fn waterline_fixture() -> (
    Arc<MemoryMessageStore>,
    Arc<crate::infrastructure::persistence::MemorySyncCursorStore>,
    StoreProvider,
) {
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
    (message_store, cursor_store, stores)
}

async fn seed_waterline_conversation(
    message_store: &Arc<MemoryMessageStore>,
    cursor_store: &Arc<crate::infrastructure::persistence::MemorySyncCursorStore>,
    conversation_id: &str,
    local_max: u64,
) {
    for seq in 1..=local_max {
        let mut message = IMMessage::try_from(flare_im_core_protocol::common::Message {
            server_id: format!("m-{seq}"),
            client_msg_id: format!("c-{seq}"),
            conversation_id: conversation_id.to_string(),
            sender_id: "u2".to_string(),
            conversation_seq: seq,
            ..Default::default()
        })
        .unwrap();
        message.conversation_seq = seq;
        message_store.save_batch(&[message]).await.unwrap();
    }
    cursor_store
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "u1".to_string(),
            conversation_id: conversation_id.to_string(),
            last_seq: local_max,
            synced_at: 1,
        })
        .await
        .unwrap();
}

pub(super) fn waterline_dispatcher(
    stores: StoreProvider,
    sync: Arc<RecordingSessionSyncRunner>,
) -> Dispatcher {
    let bus = EventBus::new();
    Dispatcher::new(
        bus.clone(),
        None,
        Some(sync),
        Some(stores),
        Arc::new(RwLock::new("u1".to_string())) as CurrentUserIdStore,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    )
}

/// 操作事件与消息共享 seq 空间。本地消息到 seq=10、游标=10 时，
/// 一条 seq=11 的操作事件（如已读回执）是**连续**的下一个 seq，不得触发全量单会话同步。
/// 修复前该判定必然假阴性 → 活跃群里每条已读/reaction 都打一次同步 RPC。
#[tokio::test]
async fn applied_operation_event_seq_does_not_trigger_message_sync() {
    let (message_store, cursor_store, stores) = waterline_fixture();
    seed_waterline_conversation(&message_store, &cursor_store, "conv-op", 10).await;
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores, sync.clone());

    dispatcher
        .dispatch(DownlinkPayload::Event(Event {
            conversation_id: "conv-op".to_string(),
            conversation_seq: 11,
            payload: Some(EventPayload::Read(
                flare_im_core_protocol::common::ReadReceiptEvent {
                    conversation_id: "conv-op".to_string(),
                    ..Default::default()
                },
            )),
            ..Default::default()
        }))
        .await
        .unwrap();

    // 给后台补拉任务留出窗口：不应有任何同步调用。
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        sync.message_sync_calls().await.is_empty(),
        "contiguous operation-event seq must not trigger a full conversation sync"
    );
}

/// 线上时序复现：事件占掉的 seq 由**信封**送达时，也必须计入连续窗口。
///
/// 生产实测每条实时消息都会触发一次补拉，即"每条消息每个在线端多一次读 RPC"。
/// 现场数字（会话 2AFZSMA4FJ4VPCVEC7）：游标 116 → 收到 seq 117 的已读回执信封
/// → 1.6 秒后收到 seq 118 的消息，随即
/// `实时消息 seq 出现缺口 cursor_seq=116`。库里 117 确实是一条 event_type=5，
/// 服务端也确实先 allocate_seq 再推——所以 117 是带着 seq 到客户端的。
#[tokio::test]
async fn event_seq_delivered_via_envelope_counts_toward_continuity() {
    let (message_store, cursor_store, stores) = waterline_fixture();
    seed_waterline_conversation(&message_store, &cursor_store, "conv-env", 116).await;
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores, sync.clone());

    // ① 已读回执占掉 117，走信封下来（线上就是这么送的）。
    dispatcher
        .dispatch(DownlinkPayload::EventEnvelope(EventEnvelope {
            conversation_id: "conv-env".to_string(),
            max_conversation_seq: 117,
            events: vec![Event {
                conversation_id: "conv-env".to_string(),
                conversation_seq: 117,
                payload: Some(EventPayload::Read(
                    flare_im_core_protocol::common::ReadReceiptEvent {
                        conversation_id: "conv-env".to_string(),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            }],
            ..Default::default()
        }))
        .await
        .unwrap();

    // ② 下一条消息落在 118：116→117(事件)→118(消息) 是连续的，不该判成缺口。
    dispatcher
        .dispatch(DownlinkPayload::MessagePush(
            flare_im_core_protocol::common::MessagePush {
                messages: vec![flare_im_core_protocol::common::Message {
                    server_id: "m-118".to_string(),
                    client_msg_id: "c-118".to_string(),
                    conversation_id: "conv-env".to_string(),
                    sender_id: "u2".to_string(),
                    conversation_seq: 118,
                    message_type: flare_im_core_protocol::common::MessageType::Text as i32,
                    ..Default::default()
                }],
                notifications: Vec::new(),
            },
        ))
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        sync.message_sync_calls().await.is_empty(),
        "事件占掉的 seq 已由信封送达并应用，不能再判成缺口——\
         否则每条实时消息都要多一次读 RPC，在线人数越多放大越狠"
    );
}

/// 反向保证：真缺口（seq 跳跃，中间既无消息行也无已应用事件）仍必须触发同步补拉。
#[tokio::test]
async fn genuine_seq_gap_still_triggers_message_sync() {
    let (message_store, cursor_store, stores) = waterline_fixture();
    seed_waterline_conversation(&message_store, &cursor_store, "conv-gap", 10).await;
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores, sync.clone());

    dispatcher
        .dispatch(DownlinkPayload::Event(Event {
            conversation_id: "conv-gap".to_string(),
            // 11..=19 从未到达 → 真缺口
            conversation_seq: 20,
            payload: Some(EventPayload::Read(
                flare_im_core_protocol::common::ReadReceiptEvent {
                    conversation_id: "conv-gap".to_string(),
                    ..Default::default()
                },
            )),
            ..Default::default()
        }))
        .await
        .unwrap();

    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("a genuine seq gap must still trigger message sync");
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conv-gap".to_string()]
    );
}

/// 事件与消息交错：连续多条操作事件逐个填充 seq，连续性判定应随之推进而始终不触发同步。
#[tokio::test]
async fn interleaved_operation_events_keep_waterline_contiguous() {
    let (message_store, cursor_store, stores) = waterline_fixture();
    seed_waterline_conversation(&message_store, &cursor_store, "conv-mix", 5).await;
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = waterline_dispatcher(stores, sync.clone());

    for seq in 6..=9u64 {
        dispatcher
            .dispatch(DownlinkPayload::Event(Event {
                conversation_id: "conv-mix".to_string(),
                conversation_seq: seq,
                event_id: format!("e-{seq}"),
                payload: Some(EventPayload::Read(
                    flare_im_core_protocol::common::ReadReceiptEvent {
                        conversation_id: "conv-mix".to_string(),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            }))
            .await
            .unwrap();
    }

    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        sync.message_sync_calls().await.is_empty(),
        "a contiguous run of operation events must stay gap-free"
    );
}

#[tokio::test]
async fn in_flight_waterline_ping_runs_follow_up_pull() {
    let bus = EventBus::new();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let sync = Arc::new(BlockingSessionSyncRunner::new());
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        Some(sync.clone()),
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .maybe_trigger_waterline_pull(
            "test",
            "conversation.waterline",
            Some("conversation-1"),
            &HashMap::new(),
        )
        .await;
    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("first waterline pull should start");

    dispatcher
        .maybe_trigger_waterline_pull(
            "test",
            "conversation.waterline",
            Some("conversation-1"),
            &HashMap::new(),
        )
        .await;
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conversation-1".to_string()]
    );

    sync.release_first.notify_one();
    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("coalesced waterline ping should run a follow-up pull");
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conversation-1".to_string(), "conversation-1".to_string()]
    );
}

#[tokio::test]
async fn unread_conversation_update_without_seq_triggers_message_sync() {
    let bus = EventBus::new();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        Some(sync.clone()),
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::Event(Event {
            conversation_id: "conversation-1".to_string(),
            conversation_seq: 0,
            payload: Some(ProtoEventPayload::Conversation(ConversationUpdateEvent {
                conversation_id: "conversation-1".to_string(),
                unread_count: 2,
                ..Default::default()
            })),
            ..Default::default()
        }))
        .await
        .unwrap();

    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("unread conversation update should trigger message sync");
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conversation-1".to_string()]
    );
}

#[tokio::test]
async fn unread_conversation_update_uses_typed_payload_conversation_id() {
    let bus = EventBus::new();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        Some(sync.clone()),
        None,
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::Event(Event {
            conversation_id: String::new(),
            conversation_seq: 0,
            payload: Some(ProtoEventPayload::Conversation(ConversationUpdateEvent {
                conversation_id: "conversation-1".to_string(),
                unread_count: 2,
                ..Default::default()
            })),
            ..Default::default()
        }))
        .await
        .unwrap();

    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("typed conversation update should trigger message sync");
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conversation-1".to_string()]
    );
}

#[tokio::test]
async fn recall_event_without_outer_conversation_id_publishes_local_message_conversation_id() {
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let message_store = Arc::new(MemoryMessageStore::new());
    let message = IMMessage {
        server_id: "server-1".to_string(),
        conversation_id: "conversation-1".to_string(),
        ..Default::default()
    };
    message_store.save_one(&message).await.unwrap();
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
        Some(stores),
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::Event(Event {
            event_id: "recall-1".to_string(),
            conversation_id: String::new(),
            payload: Some(ProtoEventPayload::Recall(MessageRecallEvent {
                server_msg_id: "server-1".to_string(),
                ..Default::default()
            })),
            ..Default::default()
        }))
        .await
        .unwrap();

    let event = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected recall event")
        .expect("bus closed");
    match event {
        SdkEvent::Message(MessageEvent::Recalled {
            conversation_id, ..
        }) => {
            assert_eq!(conversation_id, "conversation-1");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

/// Recall 先于消息到达：事件不得被吞（去重键须回滚），消息落库后重放同一事件应生效。
#[tokio::test]
async fn recall_event_before_message_arrival_is_forgotten_and_replayable() {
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
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores),
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    let recall_event = Event {
        event_id: "recall-replay-1".to_string(),
        conversation_id: "conversation-1".to_string(),
        payload: Some(ProtoEventPayload::Recall(MessageRecallEvent {
            server_msg_id: "server-1".to_string(),
            ..Default::default()
        })),
        ..Default::default()
    };

    // 本地尚无目标消息：不应发布 Recalled（事件被留待重放）。
    dispatcher
        .dispatch(DownlinkPayload::Event(recall_event.clone()))
        .await
        .unwrap();
    assert!(
        timeout(Duration::from_millis(100), receiver.recv())
            .await
            .is_err(),
        "recall without local message must not publish Recalled"
    );

    // 消息到达后重放同一事件（同 event_id）：若去重键未回滚将被永久吞掉。
    let message = IMMessage {
        server_id: "server-1".to_string(),
        conversation_id: "conversation-1".to_string(),
        ..Default::default()
    };
    message_store.save_one(&message).await.unwrap();

    dispatcher
        .dispatch(DownlinkPayload::Event(recall_event))
        .await
        .unwrap();

    let event = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("replayed recall should publish Recalled")
        .expect("bus closed");
    match event {
        SdkEvent::Message(MessageEvent::Recalled {
            conversation_id, ..
        }) => {
            assert_eq!(conversation_id, "conversation-1");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    let stored = message_store
        .get("server-1")
        .await
        .unwrap()
        .expect("message should exist");
    assert_eq!(
        stored.status,
        crate::domain::message::model::MessageStatus::Recalled
    );
}

#[tokio::test]
async fn waterline_uses_materialized_message_seq_not_cursor_seq() {
    let bus = EventBus::new();
    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new("u1".to_string()));
    let sync = Arc::new(RecordingSessionSyncRunner::new());
    let conversations =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryConversationStore::new());
    let mut conversation =
        crate::domain::Conversation::from_conversation_id("conversation-1".to_string());
    conversation.max_seq = 2;
    conversations.save_one(&conversation).await.unwrap();
    let stores = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: Arc::new(MemoryMessageStore::new()),
        conversations,
        conversation_participants: None,
        cursors: Arc::new(CursorAtSeqStore { last_seq: 2 }),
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
        Some(sync.clone()),
        Some(stores),
        current_user_id,
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus),
        MetricsRecorder::disabled(),
    );

    dispatcher
        .dispatch(DownlinkPayload::EventEnvelope(EventEnvelope {
            conversation_id: "conversation-1".to_string(),
            max_conversation_seq: 2,
            ..Default::default()
        }))
        .await
        .unwrap();

    timeout(Duration::from_millis(200), sync.notify.notified())
        .await
        .expect("waterline must pull when cursor reached but message rows are missing");
    assert_eq!(
        sync.message_sync_calls().await,
        vec!["conversation-1".to_string()]
    );
}

#[test]
fn internal_gap_detection_uses_local_window() {
    assert_eq!(
        first_internal_gap_after_from(0, &[590, 591, 596]),
        Some(591)
    );
    assert_eq!(first_internal_gap_after_from(0, &[590, 591, 592]), None);
    assert_eq!(first_internal_gap_after_from(0, &[0, 590, 590, 591]), None);
}

#[test]
fn seq_repair_cursor_stops_before_existing_local_tail_gap() {
    let cursor_seq = 100;
    let local_tail_and_incoming = [101, 103, 104];

    let contiguous = contiguous_message_seq(cursor_seq, &local_tail_and_incoming);
    assert_eq!(contiguous, 101);
    assert_eq!(
        gap_after_contiguous(contiguous, &local_tail_and_incoming),
        Some(101)
    );
}

#[test]
fn internal_gap_detection_ignores_historical_gaps_before_base() {
    assert_eq!(
        first_internal_gap_after_from(752, &[1, 2, 752, 766]),
        Some(752)
    );
    assert_eq!(
        first_internal_gap_after_from(771, &[1, 2, 766, 771, 777]),
        Some(771)
    );
    assert_eq!(first_internal_gap_after_from(752, &[1, 2, 752, 753]), None);
}

#[test]
fn seq_repair_gap_prefers_recent_window_gap_over_stale_prefix_gap() {
    let seqs = [520, 521, 624, 644, 645];

    assert_eq!(seq_repair_gap_after(419, 624, 419, &seqs), Some(624));
}

#[test]
fn seq_repair_gap_falls_back_to_prefix_gap_without_recent_gap() {
    let seqs = [421, 422, 423];

    assert_eq!(seq_repair_gap_after(419, 423, 419, &seqs), Some(419));
}

/// 游标之下是**已经证明过**的连续区间，缺口判定不能再回头翻它。
///
/// 现场数字（会话 2AFZSMA4FJ4VPCVEC7，探针实测）：
/// 已读回执占掉 136/137，游标已推进到 137，本地最后一条消息行是 135，
/// 新消息落在 138 —— 137→138 本来就是连续的，却因为"最近缺口"从
/// local_before_seq=135 起算而报出 first_gap_after=135。
/// 后果是每条实时消息都触发一次补拉：每条消息每个在线端多一次读 RPC，
/// 在线人数越多放大越狠。
#[test]
fn seq_repair_ignores_holes_below_the_proven_cursor() {
    assert_eq!(seq_repair_gap_after(137, 135, 138, &[135, 138]), None);
}

/// 反向：游标**之上**的真缺口仍必须报出来，否则漏消息。
#[test]
fn seq_repair_still_reports_gaps_above_the_cursor() {
    assert_eq!(
        seq_repair_gap_after(137, 135, 138, &[135, 138, 140]),
        Some(138)
    );
}

#[test]
fn seq_repair_backoff_is_exponential_and_capped() {
    assert_eq!(seq_repair_backoff_ms(1), 1_000);
    assert_eq!(seq_repair_backoff_ms(2), 2_000);
    assert_eq!(seq_repair_backoff_ms(3), 4_000);
    assert_eq!(seq_repair_backoff_ms(30), SEQ_REPAIR_MAX_BACKOFF_MS);
}

#[test]
fn seq_repair_state_prunes_expired_idle_entries() {
    let now = 20 * 60 * 1_000;
    let mut states = HashMap::from([
        (
            "expired".to_string(),
            SeqRepairState {
                updated_at_ms: now - SEQ_REPAIR_IDLE_TTL_MS - 1,
                next_attempt_at_ms: now - 1,
                ..Default::default()
            },
        ),
        (
            "backoff".to_string(),
            SeqRepairState {
                updated_at_ms: now - SEQ_REPAIR_IDLE_TTL_MS - 1,
                next_attempt_at_ms: now + 1_000,
                ..Default::default()
            },
        ),
        (
            "in-flight".to_string(),
            SeqRepairState {
                in_flight: true,
                updated_at_ms: now - SEQ_REPAIR_IDLE_TTL_MS - 1,
                ..Default::default()
            },
        ),
    ]);

    prune_seq_repair_state(&mut states, now);

    assert!(!states.contains_key("expired"));
    assert!(states.contains_key("backoff"));
    assert!(states.contains_key("in-flight"));
}

#[test]
fn seq_repair_state_trims_oldest_idle_entries_when_over_capacity() {
    let now = 1_000;
    let mut states = HashMap::with_capacity(SEQ_REPAIR_MAX_TRACKED_CONVERSATIONS + 2);
    for index in 0..(SEQ_REPAIR_MAX_TRACKED_CONVERSATIONS + 2) {
        states.insert(
            format!("conv-{index}"),
            SeqRepairState {
                updated_at_ms: now + index as u64,
                ..Default::default()
            },
        );
    }

    prune_seq_repair_state(&mut states, now);

    assert_eq!(states.len(), SEQ_REPAIR_MAX_TRACKED_CONVERSATIONS);
    assert!(!states.contains_key("conv-0"));
    assert!(!states.contains_key("conv-1"));
    assert!(states.contains_key("conv-2"));
}
