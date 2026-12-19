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
        Mention, MentionType, Message, MessageContent, MessageStatus, TextContent,
        message_content::Content,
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

    fn row_with_mention(seq: u64) -> Message {
        let mut message = row(seq);
        message.content = Some(MessageContent {
            content: Some(Content::Text(TextContent {
                text: "fixture @me".into(),
                mentions: vec![Mention {
                    r#type: MentionType::User as i32,
                    user_id: SELF.into(),
                    ..Default::default()
                }],
            })),
        });
        message
    }

    fn summary_with_tail(
        read: u64,
        max: u64,
        count: u32,
        mention_count: u32,
        last_message_id: Option<String>,
    ) -> ConversationsPage {
        let mut page = summary(read, max, count);
        let conversation = &mut page.conversations[0];
        conversation.mention_count = mention_count;
        conversation.mention_me = mention_count > 0;
        conversation.last_message_id = last_message_id;
        conversation.last_sender_id = Some("fixture-sender".into());
        conversation.last_message_preview = Some("fixture".into());
        page
    }

    async fn seed_read_baseline(
        root: &std::path::Path,
    ) -> (StoreProvider, EventBus, SyncApplyUseCase) {
        use crate::sqlite_test_adapter::provider::open_sqlite_store_for_user;
        let stores = open_sqlite_store_for_user(root, "fixture", "fixture", SELF)
            .await
            .unwrap();
        let bus = EventBus::new();
        let apply = sync_applier(&stores, &bus);
        late_realtime(&stores, &bus, READ).await;
        apply
            .apply_conversations(SELF, &summary(READ, READ, 0))
            .await
            .unwrap();
        (stores, bus, apply)
    }

    fn catchup_page(max_seq: u64, messages: Vec<Message>) -> SyncPage {
        SyncPage {
            conversation_id: CONVERSATION.into(),
            entries: messages
                .into_iter()
                .map(|message| SyncPageEntry {
                    conversation_seq: message.conversation_seq,
                    item: SyncPageItem::Message(message),
                })
                .collect(),
            max_conversation_seq: max_seq,
            ..Default::default()
        }
    }

    /// 1. 多条稀疏未读（P1-1）：`last_read_seq=10`，`seq=11,12` 为非消息空洞，`msg-13`、`msg-14` 未读。
    /// - 改前预期红：v1 将 `summary_seq` 推算为 `10+2=12` 且仅去重单尾 `fixture-14`，补拉 `msg-13` 时
    ///   `13 > 12` 导致 `unread_count` 误增为 `3`（断言 `caught_up.2 == 2` 失败）。
    /// - 改后预期绿：回执记录 `(summary_max_seq=14, summary_unread_credit=2)`，跨 SQLite 重开仍持久化；
    ///   补拉 `msg-13` 与 `msg-14` 依次扣完 2 额度，`unread_count` 保持 `2`、`total_unread == 2`、剩余额度 `0`。
    #[tokio::test]
    async fn sparse_summary_with_multiple_unread_messages_does_not_double_count() {
        use crate::sqlite_test_adapter::provider::open_sqlite_store_for_user;

        for reopen in [false, true] {
            let root = std::env::temp_dir().join(format!("fixture-{}", uuid::Uuid::new_v4()));
            let (mut stores, bus, mut apply) = seed_read_baseline(&root).await;
            let remote = summary_with_tail(
                READ,
                READ + 4,
                2,
                0,
                Some(format!("fixture-{}", READ + 4)),
            );
            apply.apply_conversations(SELF, &remote).await.unwrap();
            let summarized = snapshot(&stores).await;

            if reopen {
                drop(apply);
                drop(stores);
                stores = open_sqlite_store_for_user(&root, "fixture", "fixture", SELF)
                    .await
                    .unwrap();
                apply = sync_applier(&stores, &bus);
            }

            let page = catchup_page(READ + 4, vec![row(READ + 3), row(READ + 4)]);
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
            let caught_up = snapshot(&stores).await;
            let stored = stores.conversations.get(CONVERSATION).await.unwrap().unwrap();
            let receipt = crate::domain::message_projection_receipt(&stored).unwrap();

            drop(apply);
            drop(stores);
            tokio::fs::remove_dir_all(root).await.unwrap();

            assert_eq!(summarized, (0, 4, 2, 2, 1));
            assert_eq!(caught_up, (0, 4, 2, 2, 3));
            assert_eq!(receipt.summary_max_seq, READ + 4);
            assert_eq!(receipt.summary_unread_credit, 0);
        }
    }

    #[derive(Clone, Copy)]
    enum NonUnreadTailKind {
        Recalled,
        Deleted,
        SelfSent,
    }

    /// 2. 尾部撤回 / 删除 / 本人消息（P1-2）：`last_read_seq=10`，`seq=11` 为空洞，`msg-12` 为唯一未读，
    /// 尾部 `msg-13` 为已撤回 / 已删除 / 本人自发消息，服务端摘要 `last_message_id = fixture-13`。
    /// - 改前预期红：v1 将 `summary_seq=11`、`summary_unread_tail=Some("fixture-13")`，补拉 `msg-12`
    ///   不命中单尾且 `12 > 11`，导致 `unread_count` 误增为 `2`（断言 `caught_up.2 == 1` 失败）。
    /// - 改后预期绿：回执记录 `(summary_max_seq=13, summary_unread_credit=1)`，`msg-12` 扣减 1 额度，
    ///   `msg-13` 不进入未读候选既不扣额度也不累加，最终 `unread_count == 1`、`total_unread == 1`、剩余额度 `0`。
    #[tokio::test]
    async fn sparse_summary_with_recalled_deleted_or_self_tail_does_not_double_count() {
        for kind in [
            NonUnreadTailKind::Recalled,
            NonUnreadTailKind::Deleted,
            NonUnreadTailKind::SelfSent,
        ] {
            let root = std::env::temp_dir().join(format!("fixture-{}", uuid::Uuid::new_v4()));
            let (stores, _bus, apply) = seed_read_baseline(&root).await;
            let tail_seq = READ + 3;
            let remote = summary_with_tail(
                READ,
                tail_seq,
                1,
                0,
                Some(format!("fixture-{tail_seq}")),
            );
            apply.apply_conversations(SELF, &remote).await.unwrap();
            let summarized = snapshot(&stores).await;

            let mut tail_msg = row(tail_seq);
            match kind {
                NonUnreadTailKind::Recalled => {
                    tail_msg.status = MessageStatus::Recalled as i32;
                }
                NonUnreadTailKind::Deleted => {
                    tail_msg.status = MessageStatus::Deleted as i32;
                }
                NonUnreadTailKind::SelfSent => {
                    tail_msg.sender_id = SELF.into();
                }
            }
            let page = catchup_page(tail_seq, vec![row(READ + 2), tail_msg]);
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
            let caught_up = snapshot(&stores).await;
            let stored = stores.conversations.get(CONVERSATION).await.unwrap().unwrap();
            let receipt = crate::domain::message_projection_receipt(&stored).unwrap();

            drop(apply);
            drop(stores);
            tokio::fs::remove_dir_all(root).await.unwrap();

            assert_eq!(summarized, (0, 3, 1, 1, 1));
            assert_eq!(caught_up, (0, 3, 1, 1, 3));
            assert_eq!(receipt.summary_max_seq, tail_seq);
            assert_eq!(receipt.summary_unread_credit, 0);
        }
    }

    /// 3a. 单条稀疏未读（原 A2 用例 1 保留）：`last_read_seq=10`，`seq=11` 为空洞，`msg-12` 未读。
    /// - 改前预期红（相对仅 A1 基线）：`summary_seq=11` 导致 `msg-12` 误增为 `2`。
    /// - 改后预期绿：`msg-12` 消耗 1 额度，`unread_count == 1`。
    #[tokio::test]
    async fn sparse_summary_and_catchup_share_the_only_unread_message() {
        sparse_summary_with_catchup(false).await;
    }

    /// 3b. 乱序晚到（原 A2 用例 2 保留）：服务端摘要滞后少计，下发 `(read=10, max=13, unread=1)`，
    /// 随后 `msg-12` 先经实时推送到达，`msg-13` 再经补拉到达。
    /// - 改前预期红（若无额度上限而直接忽略全部 `seq <= summary_max_seq`）：两条均被吞掉，
    ///   `unread_count` 停在 `1`（断言 `caught_up.2 == 2` 失败）。
    /// - 改后预期绿：`msg-12` 耗尽 1 额度（`1 -> 0`），`msg-13` 见额度归零后累加 `+1`，
    ///   最终 `unread_count == 2`、`total_unread == 2`。
    #[tokio::test]
    async fn sparse_summary_counts_late_out_of_order_message_after_credit_is_exhausted() {
        sparse_summary_with_catchup(true).await;
    }

    async fn sparse_summary_with_catchup(late_message_first: bool) {
        let root = std::env::temp_dir().join(format!("fixture-{}", uuid::Uuid::new_v4()));
        let (stores, bus, apply) = seed_read_baseline(&root).await;
        let before = snapshot(&stores).await;

        let tail = NEW + 1 + u64::from(late_message_first);
        let remote = summary_with_tail(READ, tail, 1, 0, Some(format!("fixture-{tail}")));
        apply.apply_conversations(SELF, &remote).await.unwrap();
        let summarized = snapshot(&stores).await;
        if late_message_first {
            late_realtime(&stores, &bus, tail - 1).await;
        }
        let page = catchup_page(tail, vec![row(tail)]);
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
        let caught_up = snapshot(&stores).await;
        drop(apply);
        drop(stores);
        tokio::fs::remove_dir_all(root).await.unwrap();

        assert_eq!(before, (0, 0, 0, 0, 1));
        let offset = i64::try_from(tail - READ).unwrap();
        let unread = 1 + u32::from(late_message_first);
        assert_eq!(summarized, (0, offset, 1, 1, 1));
        assert_eq!(
            caught_up,
            (
                0,
                offset,
                unread,
                u64::from(unread),
                2 + usize::from(late_message_first)
            )
        );
    }

    /// 4. 稀疏 `@me` 提及（P1-3）：覆盖单条稀疏 `@me` 尾部与多条稀疏含 `@me` 尾部，并验证越过
    /// `summary_max_seq` 的新 `@me` 仍正常累加。
    /// - 改前预期红：v1 中 `mention_delta_for_conversation` 未消费 `unread_candidates`，补拉尾部 `@me`
    ///   会将 `mention_count` 从 `1` 误增为 `2`（断言 `after_catchup.mention_count == 1` 失败）。
    /// - 改后预期绿：回执记录 `summary_mention_credit = 1`，补拉 `@me` 扣完额度后 `mention_count` 保持 `1`、
    ///   `mention_me == true`、`summary_mention_credit == 0`；后续 `seq > summary_max_seq` 的新 `@me` 累加为 `2`。
    #[tokio::test]
    async fn sparse_summary_with_mention_tail_does_not_double_count_mentions() {
        for multi_unread in [false, true] {
            let root = std::env::temp_dir().join(format!("fixture-{}", uuid::Uuid::new_v4()));
            let (stores, _bus, apply) = seed_read_baseline(&root).await;
            let tail_seq = READ + 2 + u64::from(multi_unread);
            let expected_unread = 1 + u32::from(multi_unread);
            let remote = summary_with_tail(
                READ,
                tail_seq,
                expected_unread,
                1,
                Some(format!("fixture-{tail_seq}")),
            );
            apply.apply_conversations(SELF, &remote).await.unwrap();

            let mut messages = Vec::new();
            if multi_unread {
                messages.push(row(READ + 2));
            }
            messages.push(row_with_mention(tail_seq));
            let page = catchup_page(tail_seq, messages);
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

            let after_catchup = stores.conversations.get(CONVERSATION).await.unwrap().unwrap();
            let after_receipt = crate::domain::message_projection_receipt(&after_catchup).unwrap();
            assert_eq!(after_catchup.unread_count, expected_unread);
            assert_eq!(after_catchup.mention_count, 1);
            assert!(after_catchup.mention_me);
            assert_eq!(after_receipt.summary_unread_credit, 0);
            assert_eq!(after_receipt.summary_mention_credit, 0);

            let fresh_seq = tail_seq + 1;
            let fresh_page = catchup_page(fresh_seq, vec![row_with_mention(fresh_seq)]);
            apply
                .apply_single_conversation_page(
                    CONVERSATION,
                    SELF,
                    tail_seq,
                    &fresh_page,
                    InboundDelivery::CatchUp,
                )
                .await
                .unwrap();
            let after_fresh = stores.conversations.get(CONVERSATION).await.unwrap().unwrap();
            assert_eq!(after_fresh.unread_count, expected_unread + 1);
            assert_eq!(after_fresh.mention_count, 2);
            assert!(after_fresh.mention_me);

            drop(apply);
            drop(stores);
            tokio::fs::remove_dir_all(root).await.unwrap();
        }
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
