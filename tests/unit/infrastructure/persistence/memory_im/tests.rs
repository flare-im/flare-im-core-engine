use super::{MemoryConversationStore, MemoryMessageStore};
use crate::domain::{Conversation, IMMessage};
use crate::domain::{
    ConversationReader, ConversationWriter, MessageReader, MessageStore, MessageWriter,
    OperationApplyResult,
};
use crate::error::ErrorCode;
use flare_im_core_protocol::common::{
    MessageRetentionPolicy, MessageRetentionState, MessageStatus,
};

fn local_message(server_id: &str, client_msg_id: &str) -> IMMessage {
    let mut message = IMMessage {
        server_id: server_id.to_string(),
        client_msg_id: client_msg_id.to_string(),
        conversation_id: "conv-memory-dupe".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    message.local_state.sending = true;
    message.local_state.is_local = true;
    message
}

#[tokio::test]
async fn failed_content_conversion_leaves_the_edit_watermark_available_for_retry() {
    use flare_im_core_protocol::common::{
        ForwardContent, MessageContent, message_content::Content,
    };
    use prost::Message as _;

    let store = MemoryMessageStore::new();
    let message = local_message("enum-edit", "pending-edit");
    store.save_one(&message).await.unwrap();
    let malformed = MessageContent {
        content: Some(Content::Forward(ForwardContent {
            mode: -1,
            ..Default::default()
        })),
    }
    .encode_to_vec();
    let error = store
        .apply_edit_event("enum-edit", malformed, Some(7))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("forward.mode"));
    let stored = store.get("enum-edit").await.unwrap().unwrap();
    assert!(!stored.is_edited);
    assert!(!stored.attributes.contains_key("lastEditEventSeq"));

    let valid = crate::content::ContentBuilder::text("valid edit")
        .build()
        .encode();
    let outcome = store
        .apply_edit_event("enum-edit", valid, Some(7))
        .await
        .unwrap();
    assert_eq!(outcome, crate::domain::EditApplyResult::Applied);
}

#[tokio::test]
async fn outgoing_commit_only_publishes_after_external_storage_succeeds() {
    use crate::domain::{OutgoingSendStore, PendingSendReader, PendingSendVo};
    let messages = std::sync::Arc::new(MemoryMessageStore::new());
    let pending = std::sync::Arc::new(super::MemoryPendingSendStore::new());
    let store = super::MemoryOutgoingStore::new(messages.clone(), pending.clone());
    let local = local_message("client", "client");
    let entry = PendingSendVo {
        client_msg_id: local.client_msg_id.clone(),
        conversation_id: local.conversation_id.clone(),
        message: local.clone(),
        enqueued_at_ms: 1,
    };
    let fail = |_, _| async { Err(crate::CoreSdkError::system("write failed")) };
    assert!(store.commit_with(&local, Some(&entry), fail).await.is_err());
    assert!(messages.get("client").await.unwrap().is_none());
    assert!(
        messages
            .conversations
            .get(&local.conversation_id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(pending.list().await.unwrap().is_empty());
    store.enqueue_send(&local, &entry).await.unwrap();
    let mut ack = local.clone();
    ack.server_id = "server".into();
    ack.conversation_seq = 7;
    ack.local_state = Default::default();
    assert!(store.commit_with(&ack, None, fail).await.is_err());
    assert!(messages.get("client").await.unwrap().is_some());
    assert!(messages.get("server").await.unwrap().is_none());
    assert_eq!(pending.list().await.unwrap().len(), 1);
    store.complete_send(&ack).await.unwrap();
    store.complete_send(&ack).await.unwrap();
    assert!(pending.list().await.unwrap().is_empty());
    assert!(messages.get("client").await.unwrap().is_none());
    assert_eq!(
        messages
            .conversations
            .get(&local.conversation_id)
            .await
            .unwrap()
            .unwrap()
            .last_message_id
            .as_deref(),
        Some("server")
    );
}

#[tokio::test]
async fn indexed_windows_follow_alias_rewrites_ack_replacements_and_deletes() {
    let store = MemoryMessageStore::new();
    let mut pending = local_message("", "shared-client-id");
    pending.conversation_id = "legacy-peer".into();
    let mut unrelated = local_message("other-server", &pending.client_msg_id);
    unrelated.conversation_id = "other-chat".into();
    unrelated.conversation_seq = 9;
    store
        .save_batch(&[pending.clone(), unrelated])
        .await
        .unwrap();
    assert!(
        store
            .get_by_client_msg_id(&pending.client_msg_id)
            .await
            .unwrap()
            .is_none()
    );

    assert_eq!(
        store
            .rewrite_conversation_id("legacy-peer", "canonical-chat")
            .await
            .unwrap(),
        1
    );
    assert!(
        store
            .get_by_conversation("legacy-peer", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .get_by_conversation("canonical-chat", 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );

    let mut confirmed = pending.clone();
    confirmed.conversation_id = "canonical-chat".into();
    confirmed.server_id = "acked-server".into();
    confirmed.conversation_seq = 5;
    confirmed.local_state = Default::default();
    store
        .update_after_ack(&pending.client_msg_id, &confirmed)
        .await
        .unwrap();
    let page = store
        .get_by_conversation_after("canonical-chat", 0, 1)
        .await
        .unwrap();
    assert_eq!(page[0].server_id, "acked-server");
    assert_eq!(
        store
            .get_by_conversation("canonical-chat", 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store
            .get_by_conversation("other-chat", 0, 10)
            .await
            .unwrap()[0]
            .server_id,
        "other-server"
    );
    assert!(store.get(&pending.client_msg_id).await.unwrap().is_none());

    store.delete("other-server").await.unwrap();
    assert_eq!(
        store
            .get_by_client_msg_id(&pending.client_msg_id)
            .await
            .unwrap()
            .unwrap()
            .server_id,
        "acked-server"
    );
    store.delete("acked-server").await.unwrap();
    assert!(
        store
            .get_by_client_msg_id(&pending.client_msg_id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .oldest_conversation_seq("canonical-chat")
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn search_filters_types_before_limit_and_honors_global_keyword() {
    use crate::domain::{MessageSearchKind as Kind, MessageSearchQuery, MessageType};
    let store = MemoryMessageStore::new();
    let mut rows = Vec::new();
    for (index, kind) in [
        MessageType::Text,
        MessageType::RichText,
        MessageType::Quote,
        MessageType::Image,
        MessageType::ImageGroup,
        MessageType::Video,
        MessageType::Audio,
        MessageType::File,
    ]
    .into_iter()
    .enumerate()
    {
        let mut m = local_message(&format!("m{index}"), &format!("c{index}"));
        m.message_type = kind;
        m.created_at = 1000 - index as u64;
        m.conversation_seq = 1000 - index as u64;
        m.content = Some(crate::domain::Elem::Text(
            crate::domain::content::model::message_elem::TextElem {
                text: "needle 11".into(),
                mentions: vec![],
            },
        ));
        rows.push(m);
    }
    let mut foreign = rows[7].clone();
    foreign.server_id = "foreign".into();
    foreign.client_msg_id = "foreign-client".into();
    foreign.conversation_id = "elsewhere".into();
    rows.push(foreign);
    store.save_batch(&rows).await.unwrap();
    for (kind, expected) in [
        (Kind::Text, vec![0, 1, 2]),
        (Kind::Image, vec![3, 4]),
        (Kind::Video, vec![5]),
        (Kind::Audio, vec![6]),
        (Kind::File, vec![7]),
        (Kind::Media, vec![3, 4, 5, 6, 7]),
        (Kind::Message, vec![0, 1, 2, 3, 4, 5, 6, 7]),
    ] {
        let results = store
            .search_by_query(&MessageSearchQuery {
                conversation_id: Some("conv-memory-dupe".into()),
                keyword: Some("NEEDLE".into()),
                kinds: vec![kind],
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(
            results
                .iter()
                .map(|m| m.server_id.clone())
                .collect::<Vec<_>>(),
            expected.iter().map(|i| format!("m{i}")).collect::<Vec<_>>()
        );
    }
    let result = store
        .search_by_query(&MessageSearchQuery {
            conversation_id: Some("conv-memory-dupe".into()),
            keyword: None,
            kinds: vec![Kind::File],
            limit: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(result[0].server_id, "m7");
    assert!(store.search("absent", 50).await.unwrap().is_empty());
    assert_eq!(store.search("NEEDLE", 50).await.unwrap().len(), 9);
}

#[tokio::test]
async fn save_batch_collapses_existing_client_msg_id() {
    let store = MemoryMessageStore::new();
    let pending = local_message("client-memory-1", "client-memory-1");
    store
        .save_batch(std::slice::from_ref(&pending))
        .await
        .unwrap();

    let mut echoed = pending;
    echoed.server_id = "server-memory-1".to_string();
    echoed.conversation_seq = 10;
    echoed.status = MessageStatus::Persisted;
    echoed.local_state.sending = false;
    echoed.local_state.is_local = false;
    store.save_batch(&[echoed]).await.unwrap();

    assert!(store.get("client-memory-1").await.unwrap().is_none());
    let stored = store
        .get_by_client_msg_id("client-memory-1")
        .await
        .unwrap()
        .expect("canonical message");
    assert_eq!(stored.server_id, "server-memory-1");

    let timeline = store
        .get_by_conversation("conv-memory-dupe", 0, 10)
        .await
        .unwrap();
    assert_eq!(timeline.len(), 1);
    assert_eq!(timeline[0].server_id, "server-memory-1");
}

#[tokio::test]
async fn save_batch_keeps_distinct_server_messages_with_same_client_msg_id() {
    let store = MemoryMessageStore::new();
    let mut first = local_message("server-memory-remote-1", "client-memory-shared");
    first.conversation_seq = 10;
    first.local_state.sending = false;
    first.local_state.is_local = false;
    let mut second = local_message("server-memory-remote-2", "client-memory-shared");
    second.conversation_seq = 11;
    second.local_state.sending = false;
    second.local_state.is_local = false;

    store.save_batch(&[first, second]).await.unwrap();

    let timeline = store
        .get_by_conversation("conv-memory-dupe", 0, 10)
        .await
        .unwrap();
    let server_ids = timeline
        .iter()
        .map(|message| message.server_id.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(timeline.len(), 2);
    assert!(server_ids.contains("server-memory-remote-1"));
    assert!(server_ids.contains("server-memory-remote-2"));
}

#[tokio::test]
async fn update_after_ack_collapses_existing_client_msg_id() {
    let store = MemoryMessageStore::new();
    let stale = local_message("stale-memory-1", "client-memory-ack-1");
    store
        .save_batch(std::slice::from_ref(&stale))
        .await
        .unwrap();

    let mut acked = stale;
    acked.server_id = "server-memory-ack-1".to_string();
    acked.conversation_seq = 20;
    acked.status = MessageStatus::Sent;
    store
        .update_after_ack("client-memory-ack-1", &acked)
        .await
        .unwrap();

    assert!(store.get("stale-memory-1").await.unwrap().is_none());
    let stored = store.get("server-memory-ack-1").await.unwrap().unwrap();
    assert_eq!(stored.client_msg_id, "client-memory-ack-1");

    let timeline = store
        .get_by_conversation("conv-memory-dupe", 0, 10)
        .await
        .unwrap();
    assert_eq!(timeline.len(), 1);
    assert_eq!(timeline[0].server_id, "server-memory-ack-1");
}

#[tokio::test]
async fn read_receipt_marks_outgoing_messages_read() {
    let store = MemoryMessageStore::new();
    let mut first = local_message("server-memory-read-1", "client-memory-read-1");
    first.conversation_id = "conv-memory-read-receipt".to_string();
    first.conversation_seq = 1;
    first.status = MessageStatus::Created;
    let mut second = local_message("server-memory-read-2", "client-memory-read-2");
    second.conversation_id = "conv-memory-read-receipt".to_string();
    second.conversation_seq = 2;
    second.status = MessageStatus::Persisted;
    let mut unread_tail = local_message("server-memory-read-3", "client-memory-read-3");
    unread_tail.conversation_id = "conv-memory-read-receipt".to_string();
    unread_tail.conversation_seq = 3;
    unread_tail.status = MessageStatus::Sent;

    store
        .save_batch(&[first, second, unread_tail])
        .await
        .unwrap();
    store
        .mark_outgoing_read_upto_seq("conv-memory-read-receipt", "u1", 2)
        .await
        .unwrap();

    let first = store.get("server-memory-read-1").await.unwrap().unwrap();
    let second = store.get("server-memory-read-2").await.unwrap().unwrap();
    let tail = store.get("server-memory-read-3").await.unwrap().unwrap();
    assert!(first.is_read);
    assert_eq!(first.status, MessageStatus::Sent);
    assert!(second.is_read);
    assert_eq!(second.status, MessageStatus::Persisted);
    assert!(!tail.is_read);
}

#[tokio::test]
async fn reconcile_outgoing_read_by_peer_seq_never_downgrades_read() {
    // 读态单调:即便同步下发偏低/陈旧的 peer_read_seq(冷启摘要可能为 0 或落后),
    // 已被对方读过的消息也不回退为未读——否则「双勾过一下变单勾」。
    let store = MemoryMessageStore::new();
    let mut first = local_message("server-memory-peer-read-1", "client-memory-peer-read-1");
    first.conversation_id = "conv-memory-peer-read".to_string();
    first.conversation_seq = 1;
    first.status = MessageStatus::Sent;
    first.is_read = true;
    let mut tail = local_message("server-memory-peer-read-2", "client-memory-peer-read-2");
    tail.conversation_id = "conv-memory-peer-read".to_string();
    tail.conversation_seq = 2;
    tail.status = MessageStatus::Sent;
    tail.is_read = true;

    store.save_batch(&[first, tail]).await.unwrap();
    // 用偏低的 peer_read_seq=1 reconcile：seq=2 的 tail 曾被读,不得因此回退。
    store
        .reconcile_outgoing_read_by_peer_seq("conv-memory-peer-read", "u1", 1)
        .await
        .unwrap();

    let first = store
        .get("server-memory-peer-read-1")
        .await
        .unwrap()
        .unwrap();
    let tail = store
        .get("server-memory-peer-read-2")
        .await
        .unwrap()
        .unwrap();
    assert!(first.is_read);
    assert!(tail.is_read);
}

#[tokio::test]
async fn reaction_updates_are_visible_by_server_and_client_message_id() {
    let store = MemoryMessageStore::new();
    let message = local_message("server-memory-reaction-1", "client-memory-reaction-1");
    store.save_one(&message).await.unwrap();

    store
        .apply_reaction(
            "conv-memory-dupe",
            "server-memory-reaction-1",
            "u2",
            "thumbsup",
            flare_im_core_protocol::common::ReactionAction::Add as i32,
        )
        .await
        .unwrap();

    let reactions = store
        .list_reactions(&[
            "server-memory-reaction-1".to_string(),
            "client-memory-reaction-1".to_string(),
        ])
        .await
        .unwrap();
    let by_server = reactions
        .get("server-memory-reaction-1")
        .expect("server id reaction");
    let by_client = reactions
        .get("client-memory-reaction-1")
        .expect("client id reaction");
    assert_eq!(by_server[0].emoji, "thumbsup");
    assert_eq!(by_server[0].user_ids, vec!["u2".to_string()]);
    assert_eq!(by_client[0].count, 1);

    store
        .apply_reaction(
            "conv-memory-dupe",
            "server-memory-reaction-1",
            "u2",
            "thumbsup",
            flare_im_core_protocol::common::ReactionAction::Remove as i32,
        )
        .await
        .unwrap();

    let reactions = store
        .list_reactions(&["server-memory-reaction-1".to_string()])
        .await
        .unwrap();
    assert!(reactions.is_empty());
}

#[tokio::test]
async fn save_batch_preserves_pin_event_attributes() {
    let store = MemoryMessageStore::new();
    let message = local_message("server-memory-pin-1", "client-memory-pin-1");
    store.save_one(&message).await.unwrap();

    let applied = store
        .apply_pin_event("server-memory-pin-1", true, Some(10))
        .await
        .unwrap();
    assert_eq!(applied, OperationApplyResult::Applied);

    let mut snapshot = message.clone();
    snapshot.attributes.clear();
    store.save_one(&snapshot).await.unwrap();

    let after_snapshot = store
        .get("server-memory-pin-1")
        .await
        .unwrap()
        .expect("message");
    assert_eq!(
        after_snapshot.attributes.get("pinned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        after_snapshot
            .attributes
            .get("lastPinEventSeq")
            .map(String::as_str),
        Some("10")
    );

    let stale = store
        .apply_pin_event("server-memory-pin-1", false, Some(9))
        .await
        .unwrap();
    assert_eq!(stale, OperationApplyResult::IgnoredStale);
    let after_stale = store
        .get("server-memory-pin-1")
        .await
        .unwrap()
        .expect("message");
    assert_eq!(
        after_stale.attributes.get("pinned").map(String::as_str),
        Some("true")
    );

    let newer = store
        .apply_pin_event("server-memory-pin-1", false, Some(11))
        .await
        .unwrap();
    assert_eq!(newer, OperationApplyResult::Applied);
    store.save_one(&snapshot).await.unwrap();
    let after_unpin_snapshot = store
        .get("server-memory-pin-1")
        .await
        .unwrap()
        .expect("message");
    assert_eq!(
        after_unpin_snapshot
            .attributes
            .get("pinned")
            .map(String::as_str),
        Some("false")
    );
    assert_eq!(
        after_unpin_snapshot
            .attributes
            .get("lastPinEventSeq")
            .map(String::as_str),
        Some("11")
    );
}

#[tokio::test]
async fn conversation_save_batch_rejects_blank_conversation_id() {
    let store = MemoryConversationStore::new();
    let conversation = Conversation::from_conversation_id("   ".to_string());

    let err = store
        .save_batch(&[conversation])
        .await
        .expect_err("blank conversation id must be rejected");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[tokio::test]
async fn conversation_save_batch_does_not_roll_back_local_read_position() {
    let store = MemoryConversationStore::new();
    let mut local = Conversation::from_conversation_id("conv-memory-read".to_string());
    local.max_seq = 310;
    local.last_read_seq = 310;
    local.unread_count = 0;
    store.save_one(&local).await.unwrap();

    let mut stale = Conversation::from_conversation_id("conv-memory-read".to_string());
    stale.max_seq = 310;
    stale.last_read_seq = 20;
    stale.unread_count = 17;
    store.save_one(&stale).await.unwrap();

    let stored = store
        .get("conv-memory-read")
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(stored.max_seq, 310);
    assert_eq!(stored.last_read_seq, 310);
    assert_eq!(stored.unread_count, 0);
}

#[tokio::test]
async fn conversation_save_batch_does_not_clear_local_latest_message_with_empty_summary() {
    let store = MemoryConversationStore::new();
    let mut local = Conversation::from_conversation_id("conv-memory-latest".to_string());
    local.max_seq = 100;
    local.last_message_id = Some("msg-100".to_string());
    local.last_sender_id = Some("u2".to_string());
    local.last_message_at = Some(12_000);
    local.last_message_preview = Some("latest".to_string());
    store.save_one(&local).await.unwrap();

    let mut stale = Conversation::from_conversation_id("conv-memory-latest".to_string());
    stale.max_seq = 100;
    stale.last_read_seq = 90;
    stale.unread_count = 10;
    store.save_one(&stale).await.unwrap();

    let stored = store
        .get("conv-memory-latest")
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(stored.last_message_id.as_deref(), Some("msg-100"));
    assert_eq!(stored.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(stored.last_message_at, Some(12_000));
    assert_eq!(stored.last_message_preview.as_deref(), Some("latest"));
}

#[tokio::test]
async fn local_max_seq_tracks_materialized_messages_not_remote_summary() {
    let store = MemoryConversationStore::new();
    let mut summary = Conversation::from_conversation_id("conv-memory-seq".to_string());
    summary.max_seq = 8;
    summary.unread_count = 8;
    store.save_batch(&[summary]).await.unwrap();

    assert_eq!(
        store.get("conv-memory-seq").await.unwrap().unwrap().max_seq,
        8
    );
    assert_eq!(store.get_local_max_seq("conv-memory-seq").await.unwrap(), 0);

    store
        .update_last_message(
            "conv-memory-seq",
            "server-memory-seq-3",
            "alice",
            1_000,
            Some("latest"),
            3,
        )
        .await
        .unwrap();

    assert_eq!(
        store.get("conv-memory-seq").await.unwrap().unwrap().max_seq,
        8
    );
    assert_eq!(store.get_local_max_seq("conv-memory-seq").await.unwrap(), 3);
}

#[tokio::test]
async fn local_zero_seq_message_updates_preview_without_rolling_back_server_seq() {
    let store = MemoryConversationStore::new();
    let mut conversation = Conversation::from_conversation_id("conv-memory-preview".to_string());
    conversation.max_seq = 8;
    conversation.last_message_at = Some(1_000);
    conversation.last_message_preview = Some("server-latest".to_string());
    store.save_one(&conversation).await.unwrap();

    store
        .update_last_message(
            "conv-memory-preview",
            "client-local-1",
            "alice",
            2_000,
            Some("local pending"),
            0,
        )
        .await
        .unwrap();

    let updated = store
        .get("conv-memory-preview")
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(updated.max_seq, 8);
    assert_eq!(updated.last_message_id.as_deref(), Some("client-local-1"));
    assert_eq!(
        updated.last_message_preview.as_deref(),
        Some("local pending")
    );

    store
        .update_last_message(
            "conv-memory-preview",
            "client-stale-1",
            "alice",
            1_500,
            Some("stale local"),
            0,
        )
        .await
        .unwrap();

    let updated = store
        .get("conv-memory-preview")
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(updated.last_message_id.as_deref(), Some("client-local-1"));
    assert_eq!(
        updated.last_message_preview.as_deref(),
        Some("local pending")
    );
}

#[tokio::test]
async fn update_last_message_accepts_newer_time_when_summary_max_seq_is_ahead() {
    let store = MemoryConversationStore::new();
    let mut summary = Conversation::from_conversation_id("conv-memory-summary-ahead".to_string());
    summary.max_seq = 99;
    summary.last_message_id = Some("msg-11".to_string());
    summary.last_sender_id = Some("u1".to_string());
    summary.last_message_at = Some(11_000);
    summary.last_message_preview = Some("stale-summary".to_string());
    store.save_one(&summary).await.unwrap();

    store
        .update_last_message(
            "conv-memory-summary-ahead",
            "msg-12",
            "u2",
            12_345,
            Some("111"),
            12,
        )
        .await
        .unwrap();

    let loaded = store
        .get("conv-memory-summary-ahead")
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(loaded.max_seq, 99);
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-12"));
    assert_eq!(loaded.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(loaded.last_message_at, Some(12_345));
    assert_eq!(loaded.last_message_preview.as_deref(), Some("111"));
}

#[tokio::test]
async fn plugin_message_state_is_monotonic_and_survives_ack_and_sync() {
    let state = |version: u64, status: &str| {
        crate::domain::content::policy::json::from_value::<
            flare_im_plugin_sdk_protocol::ui::PluginMessageState,
        >(serde_json::json!({"version": version, "values": {"status": status}}))
        .unwrap()
    };
    let status = |message: &IMMessage| {
        let state = message.plugin_message_state()?;
        Some((state.version, state.values["status"].as_str()?.to_string()))
    };
    let store = MemoryMessageStore::new();
    let pending = local_message("", "client-plugin-1");
    store.save_one(&pending).await.unwrap();
    assert_eq!(
        store
            .apply_plugin_message_state("missing", &state(1, "open"))
            .await
            .unwrap(),
        OperationApplyResult::NotFound
    );
    assert_eq!(
        store
            .apply_plugin_message_state("client-plugin-1", &state(2, "open"))
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );

    let mut acked = pending;
    acked.server_id = "server-plugin-1".to_string();
    acked.local_state.sending = false;
    acked.local_state.is_local = false;
    store
        .update_after_ack("client-plugin-1", &acked)
        .await
        .unwrap();
    let stored = store.get("server-plugin-1").await.unwrap().unwrap();
    assert_eq!(status(&stored), Some((2, "open".to_string())));

    assert_eq!(
        store
            .apply_plugin_message_state("server-plugin-1", &state(1, "stale"))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    assert_eq!(
        store
            .apply_plugin_message_state("client-plugin-1", &state(2, "claimed"))
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );
    store.save_one(&acked).await.unwrap();
    store.save_one(&stored).await.unwrap();
    let after_sync = store.get("server-plugin-1").await.unwrap().unwrap();
    assert_eq!(status(&after_sync), Some((2, "claimed".to_string())));
}

#[tokio::test]
async fn plugin_shared_state_moves_forward_only_and_survives_ack_and_sync() {
    let shared = |version: u64, count: u64| flare_im_plugin_sdk_protocol::state::SharedState {
        entity: "poll-1".into(),
        version,
        values: serde_json::json!({"voterCount": count})
            .as_object()
            .unwrap()
            .clone(),
    };
    let voters = |message: &IMMessage| {
        let state = message.plugin_shared_state(None)?;
        Some((state.version, state.values["voterCount"].as_u64()?))
    };
    let store = MemoryMessageStore::new();
    let pending = local_message("", "client-shared-1");
    store.save_one(&pending).await.unwrap();
    assert_eq!(
        store
            .apply_plugin_shared_state("missing", &shared(1, 1))
            .await
            .unwrap(),
        OperationApplyResult::NotFound
    );
    assert_eq!(
        store
            .apply_plugin_shared_state("client-shared-1", &shared(2, 3))
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );
    for stale in [shared(2, 9), shared(1, 9)] {
        assert_eq!(
            store
                .apply_plugin_shared_state("client-shared-1", &stale)
                .await
                .unwrap(),
            OperationApplyResult::IgnoredStale,
            "a duplicate or older version changes nothing"
        );
    }
    let mut invalid = shared(3, 1);
    invalid.entity = "bad entity".into();
    assert!(
        store
            .apply_plugin_shared_state("client-shared-1", &invalid)
            .await
            .is_err()
    );

    let mut acked = pending;
    acked.server_id = "server-shared-1".to_string();
    acked.local_state.sending = false;
    acked.local_state.is_local = false;
    store
        .update_after_ack("client-shared-1", &acked)
        .await
        .unwrap();
    let stored = store.get("server-shared-1").await.unwrap().unwrap();
    assert_eq!(voters(&stored), Some((2, 3)));

    // History carries an older snapshot (no entity): the stored, newer one wins.
    let mut synced = acked.clone();
    synced
        .attributes
        .insert("pluginSharedStateJson".into(), r#"{"voterCount":1}"#.into());
    synced
        .attributes
        .insert("pluginSharedStateVersion".into(), "1".into());
    store.save_one(&synced).await.unwrap();
    let after_sync = store.get("server-shared-1").await.unwrap().unwrap();
    assert_eq!(voters(&after_sync), Some((2, 3)));
    // A newer snapshot from history replaces it; the entity stays with the message.
    synced
        .attributes
        .insert("pluginSharedStateJson".into(), r#"{"voterCount":5}"#.into());
    synced
        .attributes
        .insert("pluginSharedStateVersion".into(), "4".into());
    store.save_one(&synced).await.unwrap();
    let newer = store.get("server-shared-1").await.unwrap().unwrap();
    assert_eq!(voters(&newer), Some((4, 5)));
    assert_eq!(newer.attributes["pluginSharedEntity"], "poll-1");
}

/// 清空聊天记录（Web 的 IndexedDB 存储也走这里）：已读游标推进到清空水位，未读与角标不再算被清掉的。
#[tokio::test]
async fn clearing_chat_history_reads_through_the_cleared_seq() {
    let store = MemoryConversationStore::new();
    let mut conversation = Conversation::from_conversation_id("conv-memory-clear".to_string());
    conversation.max_seq = 12;
    conversation.last_read_seq = 7;
    conversation.unread_count = 5;
    conversation.last_sender_id = Some("u2".to_string());
    store.save_one(&conversation).await.unwrap();

    store
        .clear_local_chat_history("conv-memory-clear", 12)
        .await
        .unwrap();

    let cleared = store.get("conv-memory-clear").await.unwrap().unwrap();
    assert_eq!(cleared.last_read_seq, 12);
    assert_eq!(cleared.max_seq, 12);
    assert_eq!(cleared.visible_after_seq, 12);
    assert_eq!(cleared.unread_count, 0);
    assert!(cleared.last_sender_id.is_none());
    assert_eq!(crate::domain::unread_counted_in_total(&cleared), 0);
}
