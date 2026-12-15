use super::*;
use crate::domain::message::model::MessageType;
use crate::domain::message::model::retention::{ConsumedMessage, after_read_policy};
use flare_im_core_protocol::common::{
    ContentVisibility, MessageRetentionLifecycle, MessageRetentionState,
};

fn grant(payload: &[u8]) -> ConsumedMessage {
    ConsumedMessage {
        content: payload.to_vec(),
        state: MessageRetentionState {
            lifecycle: MessageRetentionLifecycle::Scheduled.into(),
            content_visibility: ContentVisibility::Available.into(),
            first_triggered_at: Some(1_000),
            expire_at: Some(11_000),
            ..Default::default()
        },
        server_time_ms: 1_100,
    }
}

fn active(kind: MessageType) -> IMMessage {
    let mut message = text_message("room", "id", "client", "should not survive");
    message.sender_id = "bob".into();
    message.message_type = kind;
    message.retention_policy = Some(after_read_policy(kind).unwrap());
    message.retention_state = Some(MessageRetentionState {
        lifecycle: MessageRetentionLifecycle::Active.into(),
        content_visibility: ContentVisibility::Hidden.into(),
        expire_at: Some(86_401_000),
        ..Default::default()
    });
    message
}

#[tokio::test]
async fn retained_sender_ack_is_locked_until_the_earliest_deadline_and_cannot_reverse_a_purge() {
    use crate::domain::message::policy::delivery::MessageDeliveryService;
    let messages = MemoryMessageStore::new();
    let mut pending = active(MessageType::Image);
    pending.retention_state = None;
    pending.client_created_at = 1_000;
    pending.created_at = 1_200;
    let sent = MessageDeliveryService::mark_sent(&pending, "id", 5, 50_000);
    assert_eq!(sent.consumption_deadline("bob"), None);
    assert!(sent.content.is_none() && sent.encoded_content.is_empty());
    assert!(pending.retention_state.is_none());
    let state = sent.retention_state.as_ref().unwrap();
    assert_eq!(state.lifecycle(), MessageRetentionLifecycle::Active);
    assert_eq!(state.content_visibility(), ContentVisibility::Hidden);
    assert_eq!(state.expire_at, Some(86_401_000));
    messages.save_one(&sent).await.unwrap();
    let mut echo = active(MessageType::Image);
    echo.retention_policy.as_mut().unwrap().expire_at = Some(86_400_100);
    echo.retention_state.as_mut().unwrap().expire_at = Some(86_400_100);
    messages.save_one(&echo).await.unwrap();
    messages.save_one(&sent).await.unwrap();
    let echo = messages.get("id").await.unwrap().unwrap();
    assert_eq!(echo.retention_state.unwrap().expire_at, Some(86_400_100));
    messages
        .apply_retention_expired_event(
            "id",
            &MessageRetentionState {
                lifecycle: MessageRetentionLifecycle::Expired.into(),
                content_visibility: ContentVisibility::Purged.into(),
                ..Default::default()
            },
            1_300,
            None,
        )
        .await
        .unwrap();
    messages.save_one(&sent).await.unwrap();
    let stored = messages.get("id").await.unwrap().unwrap();
    assert_eq!(
        stored.retention_state.unwrap().lifecycle(),
        MessageRetentionLifecycle::Expired
    );
}

#[tokio::test]
async fn retained_realtime_expiry_during_consume_keeps_only_the_inflight_grant() {
    use crate::application::commands::message::inbound::event_application::{
        MessageEventApplication, MessageEventApplier,
    };
    use crate::domain::transaction::StorePorts;
    use crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC;
    use flare_im_core_protocol::common::{
        Event, EventType, MessageRetentionExpiredEvent, event::Payload,
    };
    struct EarlyExpiry(StorePorts);
    #[async_trait::async_trait]
    impl crate::domain::message::port::MessageRetentionPort for EarlyExpiry {
        async fn consume(
            &self,
            recipient: &str,
            conversation_id: &str,
            message_id: &str,
        ) -> crate::error::Result<ConsumedMessage> {
            let event = Event {
                event_id: "consumed".into(),
                r#type: EventType::EventMessageRetentionExpired.into(),
                conversation_id: conversation_id.into(),
                conversation_seq: 0,
                payload: Some(Payload::RetentionExpired(MessageRetentionExpiredEvent {
                    conversation_id: conversation_id.into(),
                    server_msg_id: message_id.into(),
                    expired_at: 1_000,
                    state: Some(MessageRetentionState {
                        lifecycle: MessageRetentionLifecycle::Expired.into(),
                        content_visibility: ContentVisibility::Purged.into(),
                        expire_at: Some(1_000),
                        expired_at: Some(1_000),
                        ..Default::default()
                    }),
                    reader_id: None,
                })),
                ..Default::default()
            };
            let applied = MessageEventApplier::new(
                Some(&self.0),
                recipient,
                conversation_id,
                &event,
                SYNC_RECORD_CODEC,
            )
            .apply(&event)
            .await?;
            assert!(matches!(applied, MessageEventApplication::Applied(_)));
            Ok(grant(b"only once"))
        }
    }
    let stores = crate::infrastructure::persistence::in_memory_im_provider().store_ports();
    stores
        .messages
        .save_one(&active(MessageType::Text))
        .await
        .unwrap();
    let mut command = usecase(stores.messages.clone(), stores.conversations.clone());
    command.retention = Arc::new(EarlyExpiry(stores));
    let opened = command
        .mark_read_and_burn("id", Some("alice"))
        .await
        .unwrap();
    assert_eq!(opened.text.as_deref(), Some("only once"));
    assert!(
        command
            .mark_read_and_burn("id", Some("alice"))
            .await
            .unwrap()
            .expired
    );
}

#[tokio::test]
async fn retained_first_grant_never_enters_store_or_reopens_after_replay() {
    for kind in [MessageType::Text, MessageType::Image] {
        let messages = Arc::new(MemoryMessageStore::new());
        let message = active(kind);
        messages.save_one(&message).await.unwrap();
        assert!(messages.search("survive", 10).await.unwrap().is_empty());
        let projection = serde_json::to_value(messages.get("id").await.unwrap().unwrap()).unwrap();
        assert_eq!(projection["retentionPolicy"], "afterRead");
        assert_eq!(projection["retentionState"]["lifecycle"], "active");
        assert_eq!(projection["retentionState"]["contentVisibility"], "hidden");
        assert_eq!(projection["messageType"], i32::from(kind));
        assert!(projection["content"].is_null());
        assert_eq!(projection["textPreview"], "");
        let mut command = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
        let payload: &[u8] = if kind == MessageType::Text {
            b"first"
        } else {
            b"\xff\xd8\xffimage"
        };
        command.retention = Arc::new(FakeRetention {
            grant: Mutex::new(Some(grant(payload))),
        });
        let opened = command
            .mark_read_and_burn("client", Some("alice"))
            .await
            .unwrap();
        assert!(!opened.expired);
        let json = serde_json::to_value(&opened).unwrap();
        assert_eq!(json["firstTriggeredAt"], 1000);
        assert_eq!(json["expireAt"], 11000);
        assert!((1..=9900).contains(&opened.remaining_ms));
        if kind == MessageType::Text {
            assert_eq!(json["text"], "first");
            assert!(json["imageBase64"].is_null());
        } else {
            assert_eq!(json["imageBase64"], "/9j/aW1hZ2U=");
            assert!(json["text"].is_null());
        }
        messages.save_one(&message).await.unwrap();
        let stored = messages.get("id").await.unwrap().unwrap();
        assert!(stored.content.is_none() && stored.encoded_content.is_empty());
        assert!(stored.text_for_storage().is_none());
        let consumed = stored.retention_state.as_ref().unwrap();
        assert_eq!(consumed.first_triggered_at, Some(1000));
        assert_eq!(consumed.expire_at, Some(11_000));
        assert_eq!(
            stored.retention_state.unwrap().lifecycle(),
            MessageRetentionLifecycle::Expired
        );
        let second = command
            .mark_read_and_burn("id", Some("alice"))
            .await
            .unwrap();
        assert!(second.expired && second.text.is_none() && second.image.is_none());
    }
}

#[tokio::test]
async fn retained_expired_elsewhere_is_terminal_and_sender_cannot_consume() {
    let messages = Arc::new(MemoryMessageStore::new());
    let message = active(MessageType::Text);
    messages.save_one(&message).await.unwrap();
    let mut command = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
    let mut expired = grant(b"must be dropped");
    expired.state.lifecycle = MessageRetentionLifecycle::Expired.into();
    expired.state.content_visibility = ContentVisibility::Purged.into();
    command.retention = Arc::new(FakeRetention {
        grant: Mutex::new(Some(expired)),
    });
    let opened = command
        .mark_read_and_burn("id", Some("alice"))
        .await
        .unwrap();
    assert!(opened.expired && opened.text.is_none() && opened.image.is_none());
    assert!(
        command
            .mark_read_and_burn("id", Some("alice"))
            .await
            .unwrap()
            .expired
    );
    let mut own = active(MessageType::Text);
    own.server_id = "own".into();
    own.client_msg_id = "own-local".into();
    own.sender_id = "alice".into();
    messages.save_one(&own).await.unwrap();
    assert!(
        command
            .mark_read_and_burn("own", Some("alice"))
            .await
            .unwrap()
            .expired
    );
}

#[test]
fn retained_grant_accounts_for_elapsed_time_and_rejects_invalid_bodies_and_deadlines() {
    let text = grant(b"one").open(MessageType::Text, 200).unwrap();
    assert_eq!(text.remaining_ms, 9700);
    let late = grant(b"one").open(MessageType::Text, 9900).unwrap();
    assert!(late.expired && late.text.is_none());
    let mut invalid = grant(b"one");
    invalid.state.expire_at = Some(11_001);
    assert!(invalid.open(MessageType::Text, 0).is_err());
    assert!(grant(b"\xff").open(MessageType::Text, 0).is_err());
    assert!(
        grant(b"https://invalid")
            .open(MessageType::Image, 0)
            .is_err()
    );
    let mut unknown = grant(b"one");
    unknown.state.lifecycle = 999;
    assert!(unknown.open(MessageType::Text, 0).is_err());
}

#[tokio::test]
async fn retained_invalid_or_lapsed_deadline_never_releases_content() {
    let messages = Arc::new(MemoryMessageStore::new());
    let mut message = active(MessageType::Text);
    message.retention_state.as_mut().unwrap().expire_at = None;
    messages.save_one(&message).await.unwrap();
    let mut command = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
    assert!(
        command
            .mark_read_and_burn("id", Some("alice"))
            .await
            .unwrap()
            .expired
    );
    message.retention_state.as_mut().unwrap().expire_at = Some(1050);
    messages.save_one(&message).await.unwrap();
    command.retention = Arc::new(FakeRetention {
        grant: Mutex::new(Some(grant(b"late"))),
    });
    let expired = command
        .mark_read_and_burn("id", Some("alice"))
        .await
        .unwrap();
    assert!(expired.expired && expired.text.is_none());
    assert_eq!(expired.expire_at, Some(1050));
}

#[tokio::test]
async fn retained_late_grant_cannot_cross_accounts() {
    struct SwitchedAccount(Arc<RwLock<String>>);

    #[async_trait::async_trait]
    impl crate::domain::message::port::MessageRetentionPort for SwitchedAccount {
        async fn consume(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> crate::error::Result<ConsumedMessage> {
            *self.0.write().await = "another".into();
            Ok(grant(b"private"))
        }
    }

    let messages = Arc::new(MemoryMessageStore::new());
    messages.save_one(&active(MessageType::Text)).await.unwrap();
    let mut command = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
    let user = Arc::new(RwLock::new("alice".to_string()));
    command.current_user_id = user.clone();
    command.retention = Arc::new(SwitchedAccount(user));
    let result = command.mark_read_and_burn("id", Some("alice")).await;
    assert_eq!(
        result.err().unwrap().code(),
        Some(ErrorCode::PermissionDenied)
    );
    let local = messages.get("id").await.unwrap().unwrap();
    assert_eq!(
        local.retention_state.unwrap().lifecycle(),
        MessageRetentionLifecycle::Active
    );
}

#[tokio::test]
async fn retained_account_change_during_lookup_never_spends_a_grant() {
    struct SwitchOnLookup(std::sync::atomic::AtomicBool);
    #[async_trait::async_trait]
    impl CurrentUser for SwitchOnLookup {
        async fn current_user_id(&self) -> String {
            if self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
                "another".into()
            } else {
                "alice".into()
            }
        }
    }
    let messages = Arc::new(MemoryMessageStore::new());
    messages.save_one(&active(MessageType::Text)).await.unwrap();
    let mut command = usecase(messages, Arc::new(MemoryConversationStore::new()));
    let stale = command.mark_read_and_burn("id", Some("previous")).await;
    assert_eq!(
        stale.err().unwrap().code(),
        Some(ErrorCode::PermissionDenied)
    );
    command.current_user_id = Arc::new(SwitchOnLookup(Default::default()));
    let result = command.mark_read_and_burn("id", Some("alice")).await;
    assert_eq!(
        result.err().unwrap().code(),
        Some(ErrorCode::PermissionDenied)
    );
}
