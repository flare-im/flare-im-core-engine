use super::*;

/// 撤回一条计入未读的消息：会话未读减一，点名到我的同时点名数减一；同一条再撤、自己发的、已读过的
/// 都不动（X7）。
#[tokio::test]
async fn a_recall_withdraws_only_what_counted_as_unread() {
    use crate::domain::Conversation;
    let bus = EventBus::new();
    let stores = crate::infrastructure::persistence::memory_im::in_memory_im_provider();
    stores
        .conversations
        .save_one(&Conversation {
            conversation_id: "c1".to_owned(),
            max_seq: 6,
            last_read_seq: 3,
            unread_count: 3,
            mention_count: 1,
            mention_me: true,
            ..Default::default()
        })
        .await
        .unwrap();
    for (seq, sender, mention) in [
        (2, "u2", false),
        (4, "u2", true),
        (5, "u2", false),
        (6, "u1", false),
    ] {
        let message = IMMessage {
            server_id: format!("m{seq}"),
            client_msg_id: format!("client-{seq}"),
            conversation_id: "c1".to_owned(),
            conversation_seq: seq,
            sender_id: sender.to_owned(),
            mention_users: if mention {
                vec!["u1".to_owned()]
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        stores.messages.save_one(&message).await.unwrap();
    }
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        None,
        Some(stores.clone()),
        Arc::new(RwLock::new("u1".to_owned())),
        EventDeduper::new(Some(64)),
        test_notification_pipeline(bus.clone()),
        MetricsRecorder::disabled(),
    );
    let recall = |event_id: &str, seq, target: &str| Event {
        event_id: event_id.to_owned(),
        conversation_id: "c1".to_owned(),
        conversation_seq: seq,
        payload: Some(ProtoEventPayload::Recall(MessageRecallEvent {
            server_msg_id: target.to_owned(),
            ..Default::default()
        })),
        ..Default::default()
    };
    let counts = || async {
        let conversation = stores.conversations.get("c1").await.unwrap().unwrap();
        (
            conversation.unread_count,
            conversation.mention_count,
            conversation.mention_me,
        )
    };

    for event in [
        recall("e7", 7, "m4"),
        // 同一条的第二个撤回事件：已经撤回过，不再减。
        recall("e8", 8, "m4"),
        // 自己发的、已读过的：本来就没计入未读。
        recall("e9", 9, "m6"),
        recall("e10", 10, "m2"),
    ] {
        dispatcher
            .dispatch(DownlinkPayload::Event(event))
            .await
            .unwrap();
    }
    assert_eq!(counts().await, (2, 0, false));

    dispatcher
        .dispatch(DownlinkPayload::Event(recall("e11", 11, "m5")))
        .await
        .unwrap();
    assert_eq!(counts().await, (1, 0, false));
}
