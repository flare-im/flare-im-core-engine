use super::{
    is_hidden_internal_conversation, local_message_sync_start_seq, remote_conversation_target_seq,
    should_sync_messages_for_unread_delta,
};
use crate::domain::Conversation;

#[test]
fn local_sync_start_ignores_polluted_cursor_ahead_of_local_messages() {
    assert_eq!(local_message_sync_start_seq(100, 0, 0), 0);
    assert_eq!(local_message_sync_start_seq(100, 12, 0), 12);
}

#[test]
fn local_sync_start_uses_persisted_cursor_when_materialized() {
    assert_eq!(local_message_sync_start_seq(80, 100, 0), 80);
}

#[test]
fn local_sync_start_respects_local_clear_floor() {
    assert_eq!(local_message_sync_start_seq(0, 0, 50), 50);
    assert_eq!(local_message_sync_start_seq(80, 100, 90), 90);
}

#[test]
fn conversation_sync_target_infers_tail_from_unread_state() {
    let stale_summary = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 1,
        last_read_seq: 0,
        unread_count: 2,
        ..Default::default()
    };
    assert_eq!(remote_conversation_target_seq(&stale_summary), 2);

    let read_based_tail = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 1,
        last_read_seq: 10,
        unread_count: 2,
        ..Default::default()
    };
    assert_eq!(remote_conversation_target_seq(&read_based_tail), 12);

    let normal_summary = Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq: 20,
        last_read_seq: 10,
        unread_count: 0,
        ..Default::default()
    };
    assert_eq!(remote_conversation_target_seq(&normal_summary), 20);
}

#[test]
fn unread_increase_forces_message_sync() {
    assert!(should_sync_messages_for_unread_delta(0, 1));
    assert!(should_sync_messages_for_unread_delta(1, 2));
    assert!(!should_sync_messages_for_unread_delta(2, 2));
    assert!(!should_sync_messages_for_unread_delta(2, 1));
}

#[test]
fn hidden_conversation_filter_rejects_blank_and_internal_ids() {
    assert!(is_hidden_internal_conversation(""));
    assert!(is_hidden_internal_conversation("   "));
    assert!(is_hidden_internal_conversation("inbox:user-1"));
    assert!(!is_hidden_internal_conversation("conv-1"));
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
mod read_recovery {
    use super::*;
    use crate::application::InboundSource;
    use crate::application::commands::message::inbound::ApplyInbound;
    use crate::application::commands::notification::{
        NotificationHandlerRegistry, NotificationInboundPipeline,
    };
    use crate::application::commands::{EventDeduper, MessageDeduper, SyncApplyUseCase};
    use crate::domain::notification::port::InboundDelivery;
    use crate::domain::sync::{ConversationsPage, SyncPage, SyncPageEntry, SyncPageItem};
    use crate::events::{ConversationEvent, EventBus, MessageEvent, SdkEvent};
    use crate::extension::storage::StoreProvider;
    use crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC;
    use flare_im_core_protocol::common::{
        Message, MessageContent, TextContent, message_content::Content,
    };
    use std::sync::Arc;

    const READ: u64 = 10;
    const NEW: u64 = READ + 1;
    const CONVERSATION: &str = "fixture-conversation";
    const SELF: &str = "fixture-receiver";

    fn row(seq: u64) -> Message {
        Message {
            server_id: format!("fixture-{seq}"),
            conversation_id: CONVERSATION.into(),
            channel_id: CONVERSATION.into(),
            conversation_type: flare_im_core_protocol::common::ConversationType::Group as i32,
            sender_id: "fixture-sender".into(),
            conversation_seq: seq,
            content: Some(MessageContent {
                content: Some(Content::Text(TextContent {
                    text: "fixture".into(),
                    ..Default::default()
                })),
            }),
            ..Default::default()
        }
    }

    fn summary(read: u64, max: u64, count: u32) -> ConversationsPage {
        ConversationsPage {
            conversations: vec![Conversation {
                conversation_id: CONVERSATION.into(),
                channel_id: CONVERSATION.into(),
                conversation_type: crate::domain::conversation::model::ConversationType::Group,
                last_read_seq: read,
                max_seq: max,
                unread_count: count,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn sync_applier(stores: &StoreProvider, bus: &EventBus) -> SyncApplyUseCase {
        SyncApplyUseCase::new(
            &crate::runtime::executor::PlatformClock,
            SYNC_RECORD_CODEC,
            stores.store_ports(),
            bus.clone(),
            EventDeduper::new(Some(32)),
            NotificationInboundPipeline::new(
                Arc::new(NotificationHandlerRegistry::new()),
                MessageDeduper::new(Some(32)),
                bus.clone(),
            ),
        )
    }

    async fn late_realtime(stores: &StoreProvider, bus: &EventBus, seq: u64) {
        let mode = InboundSource::RealtimePush;
        let inbound = ApplyInbound::new(
            SYNC_RECORD_CODEC.incoming_ack,
            &stores.store_ports(),
            bus,
            None,
        );
        let staged = inbound
            .prepare(SELF, vec![row(seq).try_into().unwrap()], mode)
            .await
            .unwrap();
        inbound.persist(&staged.durable, SELF, mode).await.unwrap();
    }

    type Snapshot = (i64, i64, u32, u64, usize);

    async fn snapshot(stores: &StoreProvider) -> Snapshot {
        let c = stores
            .conversations
            .get(CONVERSATION)
            .await
            .unwrap()
            .unwrap();
        let rows = stores
            .messages
            .get_by_conversation(CONVERSATION, 0, 10)
            .await
            .unwrap();
        (
            c.last_read_seq as i64 - READ as i64,
            c.max_seq as i64 - READ as i64,
            c.unread_count,
            crate::domain::total_unread(stores.conversations.list().await.unwrap().iter()),
            rows.len(),
        )
    }

    async fn run(
        reopen: bool,
        summary_first: bool,
        old_present: bool,
    ) -> (Vec<Snapshot>, Vec<u32>, usize) {
        use crate::sqlite_test_adapter::provider::open_sqlite_store_for_user;
        let root = std::env::temp_dir().join(format!("fixture-{}", uuid::Uuid::new_v4()));
        let mut stores = open_sqlite_store_for_user(&root, "fixture", "fixture", SELF)
            .await
            .unwrap();
        let bus = EventBus::new();
        {
            let initial = sync_applier(&stores, &bus);
            if old_present {
                late_realtime(&stores, &bus, READ).await;
            }
            initial
                .apply_conversations(SELF, &summary(READ, READ, 0))
                .await
                .unwrap();
        }
        if reopen {
            drop(stores);
            stores = open_sqlite_store_for_user(&root, "fixture", "fixture", SELF)
                .await
                .unwrap();
        }
        let mut bus_events = bus.subscribe_raw();
        let apply = sync_applier(&stores, &bus);
        let mut states = vec![snapshot(&stores).await];
        late_realtime(&stores, &bus, READ).await;
        states.push(snapshot(&stores).await);
        let latest = summary(READ, NEW, 1);
        if summary_first {
            apply.apply_conversations(SELF, &latest).await.unwrap();
        }
        let page = SyncPage {
            conversation_id: CONVERSATION.into(),
            entries: vec![SyncPageEntry {
                conversation_seq: NEW,
                item: SyncPageItem::Message(row(NEW)),
            }],
            max_conversation_seq: NEW,
            ..Default::default()
        };
        apply
            .apply_single_conversation_page(
                CONVERSATION,
                SELF,
                READ,
                &page,
                InboundDelivery::CatchUp,
            )
            .await
            .unwrap();
        states.push(snapshot(&stores).await);
        if !summary_first {
            apply.apply_conversations(SELF, &latest).await.unwrap();
        }
        states.push(snapshot(&stores).await);
        late_realtime(&stores, &bus, NEW).await;
        apply
            .apply_conversations(SELF, &summary(READ - 1, READ, 1))
            .await
            .unwrap();
        states.push(snapshot(&stores).await);
        apply
            .apply_conversations(SELF, &summary(NEW, NEW, 0))
            .await
            .unwrap();
        states.push(snapshot(&stores).await);
        apply.apply_conversations(SELF, &latest).await.unwrap();
        states.push(snapshot(&stores).await);
        let mut unread_events = Vec::new();
        let mut new_receives = 0;
        while let Ok(event) = bus_events.try_recv() {
            match event {
                SdkEvent::Conversation(ConversationEvent::UnreadCountChanged {
                    unread_count,
                    ..
                }) => {
                    unread_events.push(unread_count);
                }
                SdkEvent::Message(MessageEvent::ReceivedBatch { messages }) => {
                    new_receives += messages
                        .iter()
                        .filter(|m| m.conversation_seq == NEW)
                        .count();
                }
                SdkEvent::Message(MessageEvent::Received { message })
                    if message.conversation_seq == NEW =>
                {
                    new_receives += 1;
                }
                _ => {}
            }
        }
        drop(apply);
        drop(stores);
        tokio::fs::remove_dir_all(root).await.unwrap();
        (states, unread_events, new_receives)
    }

    #[tokio::test]
    async fn recover_with_retained_read_history() {
        for reopen in [false, true] {
            for summary_first in [false, true] {
                let observed = run(reopen, summary_first, true).await;
                eprintln!(
                    "reopen={reopen} summary_first={summary_first} relative_snapshots={observed:?}"
                );
                assert_eq!(
                    observed,
                    (
                        vec![
                            (0, 0, 0, 0, 1),
                            (0, 0, 0, 0, 1),
                            (0, 1, 1, 1, 2),
                            (0, 1, 1, 1, 2),
                            (0, 1, 1, 1, 2),
                            (1, 1, 0, 0, 2),
                            (1, 1, 0, 0, 2)
                        ],
                        vec![1, 0],
                        1,
                    )
                );
            }
        }
    }

    #[tokio::test]
    async fn recover_with_late_unmaterialized_read_history() {
        for reopen in [false, true] {
            for summary_first in [false, true] {
                let observed = run(reopen, summary_first, false).await;
                eprintln!(
                    "reopen={reopen} summary_first={summary_first} relative_snapshots={observed:?}"
                );
                assert_eq!(
                    observed,
                    (
                        vec![
                            (0, 0, 0, 0, 0),
                            (0, 0, 0, 0, 1),
                            (0, 1, 1, 1, 2),
                            (0, 1, 1, 1, 2),
                            (0, 1, 1, 1, 2),
                            (1, 1, 0, 0, 2),
                            (1, 1, 0, 0, 2)
                        ],
                        vec![1, 0],
                        1,
                    )
                );
            }
        }
    }
}
