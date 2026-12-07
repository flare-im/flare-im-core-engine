use super::*;
use crate::domain::conversation::port::{MessageReaderState, SummaryPage};
use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::RwLock;

#[derive(Default)]
struct FakeTransport {
    calls: Mutex<Vec<(String, Vec<String>)>>,
    available: std::sync::atomic::AtomicBool,
    unread: AtomicUsize,
    fail_with: Mutex<Option<CoreSdkError>>,
}
#[async_trait]
impl ReadReceiptTransport for FakeTransport {
    async fn summaries(
        &self,
        conversation_id: &str,
        server_msg_ids: &[String],
    ) -> Result<SummaryPage> {
        self.calls
            .lock()
            .unwrap()
            .push((conversation_id.to_owned(), server_msg_ids.to_vec()));
        if let Some(error) = self.fail_with.lock().unwrap().take() {
            return Err(error);
        }
        if !self.available.load(Ordering::SeqCst) {
            return Ok(SummaryPage::default());
        }
        let unread = self.unread.load(Ordering::SeqCst) as u32;
        Ok(SummaryPage {
            available: true,
            summaries: server_msg_ids
                .iter()
                .filter(|id| !id.starts_with("other"))
                .map(|id| {
                    (
                        id.clone(),
                        MessageReadSummary {
                            read_count: 4 - unread,
                            unread_count: unread,
                            total: 4,
                        },
                    )
                })
                .collect(),
        })
    }
    async fn members(&self, request: &ReadReceiptMembersRequest) -> Result<ReadReceiptMembersPage> {
        Ok(ReadReceiptMembersPage {
            conversation_id: request.conversation_id.clone(),
            server_msg_id: request.server_msg_id.clone(),
            available: true,
            summary: Some(MessageReadSummary {
                read_count: 4,
                unread_count: 0,
                total: 4,
            }),
            user_ids: vec!["u2".into()],
            next_cursor: None,
            has_more: false,
        })
    }
}

fn group_message(server_id: &str, sender: &str, seq: u64) -> IMMessage {
    let mut message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
        server_id: server_id.into(),
        client_msg_id: format!("c-{server_id}"),
        conversation_id: "group-1".into(),
        conversation_type: ConversationType::Group as i32,
        sender_id: sender.into(),
        conversation_seq: seq,
        status: MessageStatus::Persisted as i32,
        ..Default::default()
    })
    .unwrap();
    message.conversation_seq = seq;
    message
}

fn service(transport: Arc<FakeTransport>) -> (Arc<ReadSummaryService>, EventBus) {
    let bus = EventBus::new();
    let user: Arc<dyn CurrentUser> = Arc::new(RwLock::new("me".into()));
    (
        ReadSummaryService::new(
            &crate::runtime::executor::PlatformClock,
            &crate::runtime::executor::PlatformTasks,
            transport,
            bus.clone(),
            user,
        ),
        bus,
    )
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(30)).await;
}

#[tokio::test]
async fn own_group_messages_are_fetched_in_batches_and_decorated_from_the_cache() {
    let transport = Arc::new(FakeTransport::default());
    transport.available.store(true, Ordering::SeqCst);
    transport.unread.store(1, Ordering::SeqCst);
    let (service, bus) = service(transport.clone());
    let mut changes = bus.subscribe();
    let mut messages: Vec<IMMessage> = (1..=60)
        .map(|seq| group_message(&format!("s{seq}"), "me", seq))
        .collect();
    messages.push(group_message("peer", "u2", 61));
    let mut single = group_message("single", "me", 62);
    single.conversation_type = ConversationType::Single;
    messages.push(single);
    service.decorate(&mut messages).await;
    assert!(
        messages.iter().all(|m| m.read_summary().is_none()),
        "nothing cached yet"
    );
    assert!(service.state().conversations.is_empty());
    assert!(
        transport.calls.lock().unwrap().is_empty(),
        "ordinary hydration cannot start HTTP"
    );
    bus.publish(SdkEvent::View(crate::domain::ViewUpdate {
        view_id: "timeline:1".into(),
        revision: 2,
        kind: crate::domain::ViewUpdateKind::Snapshot,
        snapshot: Some(crate::domain::ViewSnapshot::Timeline(
            crate::domain::TimelineViewSnapshot {
                conversation: None,
                messages: messages.clone(),
                has_older: false,
                has_newer: false,
                attached_to_latest: true,
                anchor_key: None,
                freshness: Some(Default::default()),
            },
        )),
        delta: None,
    }));
    settle().await;
    let calls = transport.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2, "60 own messages in two batches");
    assert_eq!(calls[0].1.len(), 50);
    assert_eq!(calls[0].1[0], "s60", "newest first");
    assert!(
        !calls
            .iter()
            .flat_map(|c| &c.1)
            .any(|id| id == "peer" || id == "single"),
        "only own group messages"
    );
    let mut announced = Vec::new();
    while let Ok(Ok(event)) = tokio::time::timeout(Duration::from_millis(100), changes.recv()).await
    {
        if let SdkEvent::Message(MessageEvent::ReadSummariesChanged {
            conversation_id,
            message_ids,
        }) = event
        {
            assert_eq!(conversation_id, "group-1");
            announced.extend(message_ids);
        }
    }
    assert!(
        announced.iter().any(|id| id == "s60"),
        "views are told to read again, naming the messages: {announced:?}"
    );
    assert!(
        !announced.iter().any(|id| id == "peer" || id == "single"),
        "only messages whose summary moved are named"
    );
    service.decorate(&mut messages).await;
    assert_eq!(
        messages[0].receipt_view().read_summary,
        Some(MessageReadSummary {
            read_count: 3,
            unread_count: 1,
            total: 4
        })
    );
    assert!(messages[60].read_summary().is_none());
    settle().await;
    assert_eq!(
        transport.calls.lock().unwrap().len(),
        2,
        "fresh cache, no refetch"
    );
}

#[tokio::test]
async fn large_groups_are_not_asked_again() {
    let transport = Arc::new(FakeTransport::default());
    let (service, _bus) = service(transport.clone());
    let messages = [group_message("s1", "me", 1)];
    service.observe(messages.iter()).await;
    settle().await;
    service.observe(messages.iter()).await;
    settle().await;
    assert_eq!(transport.calls.lock().unwrap().len(), 1);
    assert!(messages[0].read_summary().is_none());
}

#[tokio::test]
async fn read_receipts_refresh_only_older_unread_own_messages_after_a_debounce() {
    let transport = Arc::new(FakeTransport::default());
    transport.available.store(true, Ordering::SeqCst);
    transport.unread.store(2, Ordering::SeqCst);
    let (service, bus) = service(transport.clone());
    let mut messages = vec![group_message("s1", "me", 1), group_message("s5", "me", 5)];
    service.observe(messages.iter()).await;
    settle().await;
    assert_eq!(transport.calls.lock().unwrap().len(), 1);
    transport.unread.store(0, Ordering::SeqCst);
    // My own read receipt changes nothing.
    service.on_read_receipt("group-1", "me", 9);
    // Another member read up to seq 3, through the bus.
    bus.publish(SdkEvent::Message(MessageEvent::ReadReceipt {
        conversation_id: "group-1".into(),
        event: flare_im_core_protocol_grpc_types::common::ReadReceiptEvent {
            conversation_id: "group-1".into(),
            user_id: "u2".into(),
            read_seq: 3,
            ..Default::default()
        },
    }));
    settle().await;
    assert_eq!(transport.calls.lock().unwrap().len(), 1, "debounced");
    tokio::time::sleep(Duration::from_millis(
        READ_EVENT_DEBOUNCE_MS.max(MIN_FETCH_INTERVAL_MS) + 200,
    ))
    .await;
    let calls = transport.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].1, vec!["s1".to_string()], "only seq <= read_seq");
    service.decorate(&mut messages).await;
    assert_eq!(
        messages[0].receipt_view().status,
        crate::domain::MessageReceiptStatus::Read
    );
    assert_eq!(messages[1].read_summary().unwrap().unread_count, 2);
}

#[tokio::test]
async fn transient_failures_back_off_and_refusals_skip_the_conversation() {
    let transport = Arc::new(FakeTransport::default());
    transport.available.store(true, Ordering::SeqCst);
    *transport.fail_with.lock().unwrap() = Some(CoreSdkError::localized(
        ErrorCode::ServiceUnavailable,
        "unavailable",
    ));
    let (service, _bus) = service(transport.clone());
    let messages = [group_message("s1", "me", 1)];
    service.observe(messages.iter()).await;
    settle().await;
    assert_eq!(transport.calls.lock().unwrap().len(), 1);
    {
        let state = service.state();
        let conversation = &state.conversations["group-1"];
        assert_eq!(conversation.failures, 1);
        assert!(conversation.wanted.contains_key("s1"), "kept for the retry");
        assert!(conversation.armed, "a retry is scheduled");
    }
    let mut params = HashMap::new();
    params.insert("httpStatus".to_string(), "403".to_string());
    let refused = CoreSdkError::Localized {
        code: ErrorCode::PermissionDenied,
        reason: "denied".into(),
        details: None,
        params: Some(params),
        timestamp: chrono::Utc::now(),
    };
    assert!(!is_transient(&refused));
    assert!(is_transient(&CoreSdkError::localized(
        ErrorCode::ServiceUnavailable,
        "x"
    )));
}

#[tokio::test]
async fn the_members_page_passes_through_and_refreshes_a_cached_summary() {
    let transport = Arc::new(FakeTransport::default());
    transport.available.store(true, Ordering::SeqCst);
    transport.unread.store(1, Ordering::SeqCst);
    let (service, _bus) = service(transport.clone());
    let mut messages = vec![group_message("s1", "me", 1)];
    service.observe(messages.iter()).await;
    settle().await;
    let page = service
        .members(ReadReceiptMembersRequest {
            conversation_id: "group-1".into(),
            server_msg_id: "s1".into(),
            state: MessageReaderState::Read,
            cursor: None,
            limit: Some(1000),
        })
        .await
        .unwrap();
    assert_eq!(page.user_ids, vec!["u2".to_string()]);
    service.decorate(&mut messages).await;
    assert_eq!(messages[0].read_summary().unwrap().unread_count, 0);
    assert!(
        service
            .members(ReadReceiptMembersRequest {
                conversation_id: "group 1".into(),
                server_msg_id: "s1".into(),
                state: MessageReaderState::Unread,
                cursor: None,
                limit: None,
            })
            .await
            .is_err()
    );
    let json = serde_json::to_value(&page).unwrap();
    assert_eq!(json["userIds"], serde_json::json!(["u2"]));
    assert_eq!(json["hasMore"], serde_json::json!(false));
}
#[test]
fn summary_cache_waits_for_capacity_when_all_conversations_have_work() {
    let mut state = super::State::default();
    for index in 0..super::MAX_CONVERSATIONS {
        let conversation = state
            .conversation(&index.to_string(), index as u64)
            .unwrap();
        conversation.in_flight = index % 2 == 0;
        conversation.armed = index % 2 != 0;
    }

    assert!(state.conversation("overflow", 100).is_none());
    let first = state.conversations.get_mut("0").unwrap();
    first.in_flight = false;
    assert!(state.conversation("overflow", 101).is_some());
    assert!(!state.conversations.contains_key("0"));
    assert_eq!(state.conversations.len(), super::MAX_CONVERSATIONS);
}
