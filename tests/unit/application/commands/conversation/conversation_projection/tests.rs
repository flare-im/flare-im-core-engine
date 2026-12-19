use super::ConversationProjectionApplier;
use crate::application::InboundSource;
use crate::domain::message::model::MessageLocalState;
use crate::domain::{Conversation, ConversationListQuery, IMMessage};
use crate::domain::{
    ConversationReader, ConversationWriter, MessageReader, MessageStore, MessageWriter,
    SyncCursorReader, SyncCursorVo, SyncCursorWriter,
};
use crate::error::Result;
use crate::events::{ConversationEvent, EventBus, SdkEvent};
use crate::extension::storage::StoreProvider;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tokio::time::{Duration, timeout};

struct MemoryConversationStore {
    data: RwLock<HashMap<String, Conversation>>,
    materialized_max_seq: RwLock<HashMap<String, u64>>,
}

impl MemoryConversationStore {
    fn new() -> Self {
        Self {
            data: RwLock::new(HashMap::new()),
            materialized_max_seq: RwLock::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl ConversationReader for MemoryConversationStore {
    async fn get(&self, conversation_id: &str) -> Result<Option<Conversation>> {
        Ok(self.data.read().await.get(conversation_id).cloned())
    }

    async fn list(&self) -> Result<Vec<Conversation>> {
        Ok(self.data.read().await.values().cloned().collect())
    }
}

#[async_trait]
impl ConversationWriter for MemoryConversationStore {
    async fn commit_message_projection(
        &self,
        expected: &Conversation,
        projected: &Conversation,
    ) -> Result<bool> {
        let seq = crate::domain::message_projection_receipt(projected)?.materialized_seq;
        let mut data = self.data.write().await;
        let Some(current) = data.get_mut(&expected.conversation_id) else {
            return Ok(false);
        };
        if !crate::domain::message_projection_matches(current, expected) {
            return Ok(false);
        }
        crate::domain::copy_message_projection(current, projected);
        drop(data);
        let mut materialized = self.materialized_max_seq.write().await;
        let value = materialized
            .entry(projected.conversation_id.clone())
            .or_default();
        *value = (*value).max(seq);
        Ok(true)
    }

    async fn save_batch(&self, conversations: &[Conversation]) -> Result<()> {
        let mut data = self.data.write().await;
        for conversation in conversations {
            data.insert(conversation.conversation_id.clone(), conversation.clone());
        }
        Ok(())
    }

    async fn save_one(&self, conversation: &Conversation) -> Result<()> {
        self.save_batch(std::slice::from_ref(conversation)).await
    }

    async fn update_unread(
        &self,
        conversation_id: &str,
        unread_count: u32,
        last_read_seq: u64,
    ) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conversation) = data.get_mut(conversation_id) {
            conversation.unread_count = unread_count;
            conversation.last_read_seq = last_read_seq;
            if unread_count == 0 {
                conversation.mention_count = 0;
                conversation.mention_me = false;
            }
        }
        Ok(())
    }

    async fn set_pinned(&self, _conversation_id: &str, _pinned: bool) -> Result<()> {
        Ok(())
    }

    async fn set_muted(&self, _conversation_id: &str, _muted: bool) -> Result<()> {
        Ok(())
    }

    async fn set_notify_all(&self, _conversation_id: &str, _enabled: bool) -> Result<()> {
        Ok(())
    }

    async fn set_archived(&self, _conversation_id: &str, _archived: bool) -> Result<()> {
        Ok(())
    }

    async fn mark_unread(&self, _conversation_id: &str) -> Result<u32> {
        Ok(1)
    }

    async fn update_draft(&self, _conversation_id: &str, _draft: Option<&str>) -> Result<()> {
        Ok(())
    }

    async fn delete(&self, _conversation_id: &str) -> Result<()> {
        self.materialized_max_seq
            .write()
            .await
            .remove(_conversation_id);
        Ok(())
    }

    async fn merge_conversation_identity(
        &self,
        from_conversation_id: &str,
        to_conversation_id: &str,
    ) -> Result<()> {
        let from = from_conversation_id.trim();
        let to = to_conversation_id.trim();
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(());
        }
        let mut data = self.data.write().await;
        if let Some(mut conversation) = data.remove(from) {
            conversation.conversation_id = to.to_string();
            data.entry(to.to_string()).or_insert(conversation);
        }
        let mut materialized = self.materialized_max_seq.write().await;
        let from_seq = materialized.remove(from).unwrap_or(0);
        let to_seq = materialized.get(to).copied().unwrap_or(0);
        if from_seq > 0 || to_seq > 0 {
            materialized.insert(to.to_string(), from_seq.max(to_seq));
        }
        Ok(())
    }

    async fn clear_local_chat_history(
        &self,
        _conversation_id: &str,
        _cleared_through_seq: u64,
    ) -> Result<()> {
        Ok(())
    }

    async fn update_last_message(
        &self,
        conversation_id: &str,
        last_message_id: &str,
        last_sender_id: &str,
        last_message_at: u64,
        last_message_preview: Option<&str>,
        max_seq: u64,
    ) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conversation) = data.get_mut(conversation_id) {
            conversation.last_message_id = Some(last_message_id.to_string());
            conversation.last_sender_id = Some(last_sender_id.to_string());
            conversation.last_message_at = Some(last_message_at);
            conversation.last_message_preview =
                last_message_preview.map(std::string::ToString::to_string);
            conversation.max_seq = conversation.max_seq.max(max_seq);
        }
        let mut materialized = self.materialized_max_seq.write().await;
        let previous = materialized.get(conversation_id).copied().unwrap_or(0);
        materialized.insert(conversation_id.to_string(), previous.max(max_seq));
        Ok(())
    }

    async fn recompute_unread_for_user(
        &self,
        conversation_id: &str,
        current_user_id: &str,
    ) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conversation) = data.get_mut(conversation_id) {
            let is_self_message = conversation
                .last_sender_id
                .as_deref()
                .map(|sender| sender == current_user_id)
                .unwrap_or(false);
            conversation.unread_count =
                if is_self_message || conversation.max_seq <= conversation.last_read_seq {
                    0
                } else {
                    (conversation
                        .max_seq
                        .saturating_sub(conversation.last_read_seq)) as u32
                };
        }
        Ok(())
    }

    async fn get_local_max_seq(&self, conversation_id: &str) -> Result<u64> {
        Ok(self
            .materialized_max_seq
            .read()
            .await
            .get(conversation_id)
            .copied()
            .unwrap_or(0))
    }
}

struct NoopMessageStore;
struct NoopSyncCursorStore;

#[async_trait]
impl MessageReader for NoopMessageStore {
    async fn get(&self, _message_id: &str) -> Result<Option<IMMessage>> {
        Ok(None)
    }

    async fn get_by_client_msg_id(&self, _client_msg_id: &str) -> Result<Option<IMMessage>> {
        Ok(None)
    }

    async fn get_local_unsent(&self, _conversation_id: &str) -> Result<Vec<IMMessage>> {
        Ok(Vec::new())
    }

    async fn get_by_conversation(
        &self,
        _conversation_id: &str,
        _before_seq: u64,
        _limit: u32,
    ) -> Result<Vec<IMMessage>> {
        Ok(Vec::new())
    }

    async fn search(&self, _keyword: &str, _limit: u32) -> Result<Vec<IMMessage>> {
        Ok(Vec::new())
    }

    async fn search_in_conversation(
        &self,
        _conversation_id: &str,
        _keyword: &str,
        _limit: u32,
    ) -> Result<Vec<IMMessage>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl MessageWriter for NoopMessageStore {
    async fn save_batch(&self, _messages: &[IMMessage]) -> Result<()> {
        Ok(())
    }

    async fn save_one(&self, _message: &IMMessage) -> Result<()> {
        Ok(())
    }

    async fn update_status(
        &self,
        _message_id: &str,
        _status: crate::domain::message::model::MessageStatus,
    ) -> Result<u64> {
        Ok(0)
    }

    async fn update_content(&self, _message_id: &str, _new_content: Vec<u8>) -> Result<bool> {
        Ok(false)
    }

    async fn delete(&self, _message_id: &str) -> Result<()> {
        Ok(())
    }

    async fn rewrite_conversation_id(
        &self,
        _from_conversation_id: &str,
        _to_conversation_id: &str,
    ) -> Result<u64> {
        Ok(0)
    }

    async fn update_after_ack(&self, _client_msg_id: &str, _message: &IMMessage) -> Result<()> {
        Ok(())
    }
}

impl MessageStore for NoopMessageStore {}

#[async_trait]
impl SyncCursorReader for NoopSyncCursorStore {
    async fn get_conversation_cursor(
        &self,
        _user_id: &str,
        _conversation_id: &str,
    ) -> Result<Option<SyncCursorVo>> {
        Ok(None)
    }

    async fn get_raw(&self, _key: &str) -> Result<Option<String>> {
        Ok(None)
    }
}

#[async_trait]
impl SyncCursorWriter for NoopSyncCursorStore {
    async fn save_conversation_cursor(&self, _cursor: &SyncCursorVo) -> Result<()> {
        Ok(())
    }

    async fn save_raw(&self, _key: &str, _cursor: &str) -> Result<()> {
        Ok(())
    }
}

fn stores() -> (Arc<MemoryConversationStore>, StoreProvider) {
    let conversations = Arc::new(MemoryConversationStore::new());
    let store_provider = StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages: Arc::new(NoopMessageStore),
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
    (conversations, store_provider)
}

fn conversation_summary(max_seq: u64, last_read_seq: u64, unread_count: u32) -> Conversation {
    Conversation {
        conversation_id: "conv-1".to_string(),
        max_seq,
        last_read_seq,
        unread_count,
        ..Default::default()
    }
}

fn text_message(server_id: &str, conversation_seq: u64, text: &str) -> IMMessage {
    let mut message = IMMessage {
        server_id: server_id.to_string(),
        client_msg_id: format!("client-{server_id}"),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq,
        created_at: conversation_seq,
        client_created_at: conversation_seq,
        content: Some(crate::domain::Elem::Text(
            crate::domain::content::model::message_elem::TextElem {
                text: text.to_string(),
                mentions: Vec::new(),
            },
        )),
        ..Default::default()
    };
    message.materialize_encoded_content_from_elem();
    message
}

fn pending_text_message(client_msg_id: &str, sort_ts: u64, text: &str) -> IMMessage {
    let mut message = text_message("", 0, text);
    message.client_msg_id = client_msg_id.to_string();
    message.sender_id = "u1".to_string();
    message.created_at = sort_ts.saturating_sub(10);
    message.client_created_at = sort_ts;
    message.local_state = MessageLocalState {
        sending: true,
        failed: false,
        is_local: true,
        uploading: false,
        upload_progress: 0,
        sort_ts,
        pending_uploads: Vec::new(),
        send_original: false,
    };
    message
}

#[tokio::test]
async fn remote_message_updates_unread_once_and_publishes_change() {
    let (conversations, stores) = stores();
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus.clone());

    let message = IMMessage {
        server_id: "server-1".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        ..Default::default()
    };

    applier.apply_messages(&[message], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 1);

    let event = timeout(Duration::from_millis(200), receiver.recv())
        .await
        .expect("expected unread event")
        .expect("bus closed");
    match event {
        SdkEvent::Conversation(ConversationEvent::UnreadCountChanged {
            conversation_id,
            unread_count,
        }) => {
            assert_eq!(conversation_id, "conv-1");
            assert_eq!(unread_count, 1);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let second = timeout(Duration::from_millis(80), receiver.recv()).await;
    assert!(second.is_err(), "should publish unread change only once");
}

#[tokio::test]
async fn remote_mention_updates_conversation_projection() {
    let (conversations, stores) = stores();
    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);

    let message = IMMessage {
        server_id: "server-mention".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        mention_users: vec!["u1".to_string()],
        ..Default::default()
    };

    applier.apply_messages(&[message], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 1);
    assert_eq!(updated.mention_count, 1);
    assert!(updated.mention_me);

    let mentioned = conversations
        .list_by_query(&ConversationListQuery {
            mention_me_only: true,
            ..ConversationListQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(mentioned.len(), 1);
    assert_eq!(mentioned[0].conversation_id, "conv-1");

    conversations.update_unread("conv-1", 0, 5).await.unwrap();
    let cleared = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(cleared.unread_count, 0);
    assert_eq!(cleared.mention_count, 0);
    assert!(!cleared.mention_me);
    let mentioned = conversations
        .list_by_query(&ConversationListQuery {
            mention_me_only: true,
            ..ConversationListQuery::default()
        })
        .await
        .unwrap();
    assert!(mentioned.is_empty());
}

#[tokio::test]
async fn self_message_does_not_increment_unread() {
    let (conversations, stores) = stores();
    let bus = EventBus::new();
    let mut receiver = bus.subscribe_raw();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);

    let message = IMMessage {
        server_id: "server-2".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        conversation_seq: 7,
        ..Default::default()
    };

    applier.apply_messages(&[message], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 0);
    let event = timeout(Duration::from_millis(80), receiver.recv()).await;
    assert!(event.is_err(), "self message should not emit unread change");
}

#[tokio::test]
async fn higher_seq_wins_for_last_message_projection() {
    let (conversations, stores) = stores();
    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);

    let older = IMMessage {
        server_id: "server-old".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 2,
        ..Default::default()
    };

    let newer = IMMessage {
        server_id: "server-new".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 9,
        ..Default::default()
    };

    applier.apply_messages(&[older, newer], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.last_message_id.as_deref(), Some("server-new"));
    assert_eq!(updated.max_seq, 9);
    assert_eq!(updated.unread_count, 2);
}

#[tokio::test]
async fn later_local_pending_message_wins_last_message_projection_when_seq_is_zero() {
    let (conversations, stores) = stores();
    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);

    let first = pending_text_message("client-first", 1_000, "first pending");
    let second = pending_text_message("client-second", 2_000, "second pending");

    applier
        .apply_messages(&[first, second], "u1")
        .await
        .unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert!(
        updated
            .last_message_preview
            .as_deref()
            .unwrap_or_default()
            .contains("second pending")
    );
    assert_eq!(updated.last_message_at, Some(2_000));
    assert_eq!(updated.max_seq, 0);
    assert_eq!(updated.unread_count, 0);
}

#[tokio::test]
async fn projected_preview_uses_materialized_message_waterline_not_remote_summary_max_seq() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(2, 0, 2);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);

    applier
        .apply_synced_messages(&[text_message("server-1", 1, "first preview")], "u1")
        .await
        .unwrap();

    let first = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(first.max_seq, 2);
    assert_eq!(first.last_message_id.as_deref(), Some("server-1"));
    assert!(
        first
            .last_message_preview
            .as_deref()
            .unwrap_or_default()
            .contains("first preview")
    );
    assert_eq!(conversations.get_local_max_seq("conv-1").await.unwrap(), 1);

    applier
        .apply_synced_messages(&[text_message("server-2", 2, "second preview")], "u1")
        .await
        .unwrap();

    let second = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(second.max_seq, 2);
    assert_eq!(second.last_message_id.as_deref(), Some("server-2"));
    assert!(
        second
            .last_message_preview
            .as_deref()
            .unwrap_or_default()
            .contains("second preview")
    );
    assert_eq!(conversations.get_local_max_seq("conv-1").await.unwrap(), 2);
}

#[tokio::test]
async fn incoming_single_message_repairs_existing_wrong_channel_id() {
    let (conversations, stores) = stores();
    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);

    conversations
        .save_one(&Conversation {
            conversation_id: "1A-single".to_string(),
            conversation_type: crate::domain::conversation::model::ConversationType::Single,
            channel_id: "me".to_string(),
            display_name: "me".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let message = IMMessage {
        server_id: "server-peer".to_string(),
        conversation_id: "1A-single".to_string(),
        conversation_type: crate::domain::conversation::model::ConversationType::Single,
        sender_id: "peer".to_string(),
        conversation_seq: 1,
        created_at: 12_345,
        ..Default::default()
    };

    applier.apply_messages(&[message], "me").await.unwrap();

    let updated = conversations.get("1A-single").await.unwrap().unwrap();
    assert_eq!(updated.channel_id, "peer");
    assert_eq!(
        updated.conversation_type,
        crate::domain::conversation::model::ConversationType::Single
    );
    assert_eq!(
        updated.display_name, "",
        "the repaired name column must not hold an id"
    );
}

/// 首条消息建出的壳会话不带名字：消息里只有 id。
#[tokio::test]
async fn first_message_shell_conversations_store_no_name() {
    use crate::domain::conversation::model::ConversationType;
    let (conversations, stores) = stores();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), EventBus::new());
    let message = |conversation_id: &str, kind: ConversationType, channel: &str| IMMessage {
        server_id: format!("server-{conversation_id}"),
        conversation_id: conversation_id.to_string(),
        conversation_type: kind,
        channel_id: channel.to_string(),
        sender_id: "peer".to_string(),
        sender_name: "Peer at send time".to_string(),
        conversation_seq: 1,
        created_at: 1_000,
        ..Default::default()
    };
    applier
        .apply_messages(
            &[
                message("1A-new", ConversationType::Single, "peer"),
                message("1A-blank", ConversationType::Single, ""),
                message("2A-new", ConversationType::Group, "g1"),
            ],
            "me",
        )
        .await
        .unwrap();
    for conversation_id in ["1A-new", "1A-blank", "2A-new"] {
        let created = conversations.get(conversation_id).await.unwrap().unwrap();
        assert_eq!(created.display_name, "", "{conversation_id}");
    }
}

#[tokio::test]
async fn realtime_message_recovers_unread_when_summary_advanced_with_zero_unread() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(5, 4, 0);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);
    let message = IMMessage {
        server_id: "server-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        ..Default::default()
    };

    applier.apply_messages(&[message], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 1);
    assert_eq!(updated.last_read_seq, 4);
}

#[tokio::test]
async fn realtime_message_at_the_read_position_stays_read() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(5, 5, 0);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);
    let message = IMMessage {
        server_id: "server-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        ..Default::default()
    };

    applier.apply_messages(&[message], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 0);
    assert_eq!(updated.last_read_seq, 5);
}

#[tokio::test]
async fn realtime_messages_increment_only_beyond_the_read_position() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(5, 5, 0);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);
    let first = IMMessage {
        server_id: "server-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        ..Default::default()
    };

    let second = IMMessage {
        server_id: "server-6".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 6,
        ..Default::default()
    };

    applier.apply_messages(&[first], "u1").await.unwrap();
    applier.apply_messages(&[second], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 1);
    assert_eq!(updated.last_read_seq, 5);
    assert_eq!(updated.max_seq, 6);
}

#[tokio::test]
async fn realtime_message_does_not_double_count_when_summary_already_has_unread() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(5, 4, 1);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);
    let message = IMMessage {
        server_id: "server-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        ..Default::default()
    };

    applier.apply_messages(&[message], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 1);
    assert_eq!(updated.last_read_seq, 4);
}

#[tokio::test]
async fn realtime_messages_increment_after_summary_credit_is_exhausted() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(8, 4, 1);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);
    let mut messages = Vec::new();
    for seq in 6..=8 {
        let message = IMMessage {
            server_id: format!("server-{seq}"),
            conversation_id: "conv-1".to_string(),
            sender_id: "u2".to_string(),
            conversation_seq: seq,
            ..Default::default()
        };
        messages.push(message);
    }

    applier.apply_messages(&messages, "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    // One message consumes the bounded summary credit (1 -> 0); the remaining two heal unread.
    assert_eq!(updated.unread_count, 3);
    assert_eq!(updated.last_read_seq, 4);

    let late_fifth = IMMessage {
        server_id: "server-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        ..Default::default()
    };
    applier.apply_messages(&[late_fifth], "u1").await.unwrap();
    let healed = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(healed.unread_count, 4);
    assert_eq!(healed.last_read_seq, 4);
}

#[tokio::test]
async fn sync_replay_heals_under_counted_summary_with_fresh_messages() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(8, 4, 1);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);
    let mut messages = Vec::new();
    for seq in 6..=8 {
        let message = IMMessage {
            server_id: format!("server-{seq}"),
            conversation_id: "conv-1".to_string(),
            sender_id: "u2".to_string(),
            conversation_seq: seq,
            ..Default::default()
        };
        messages.push(message);
    }

    applier
        .apply_synced_messages(&messages, "u1")
        .await
        .unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    // One message consumes the bounded summary credit (1 -> 0); the remaining two heal unread.
    assert_eq!(updated.unread_count, 3);
    assert_eq!(updated.last_read_seq, 4);

    let late_fifth = IMMessage {
        server_id: "server-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 5,
        ..Default::default()
    };
    applier
        .apply_synced_messages(&[late_fifth], "u1")
        .await
        .unwrap();
    let healed = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(healed.unread_count, 4);
    assert_eq!(healed.last_read_seq, 4);
}

#[tokio::test]
async fn sync_replay_preserves_server_summary_unread_inside_known_tail() {
    let (conversations, stores) = stores();
    let summary = conversation_summary(10, 7, 3);
    conversations.save_one(&summary).await.unwrap();

    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);
    let message = IMMessage {
        server_id: "server-8".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 8,
        ..Default::default()
    };

    applier
        .apply_synced_messages(&[message], "u1")
        .await
        .unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.unread_count, 3);
    assert_eq!(updated.last_read_seq, 7);
}

#[tokio::test]
async fn older_message_arriving_later_does_not_roll_back_last_message() {
    let (conversations, stores) = stores();
    let bus = EventBus::new();
    let applier = ConversationProjectionApplier::new(stores.store_ports(), bus);

    let newer = IMMessage {
        server_id: "server-new".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 9,
        ..Default::default()
    };

    let older = IMMessage {
        server_id: "server-old".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u2".to_string(),
        conversation_seq: 2,
        ..Default::default()
    };

    applier.apply_messages(&[newer], "u1").await.unwrap();
    applier.apply_messages(&[older], "u1").await.unwrap();

    let updated = conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(updated.last_message_id.as_deref(), Some("server-new"));
    assert_eq!(updated.max_seq, 9);
}
#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn failed_projection_is_replayed_after_message_storage_and_survives_a_new_applier() {
    use crate::application::commands::notification::{
        NotificationHandlerRegistry, NotificationInboundPipeline,
    };
    use crate::application::commands::{EventDeduper, MessageDeduper, SyncApplyUseCase};
    use crate::domain::notification::port::InboundDelivery;
    use crate::domain::sync::{SyncPage, SyncPageEntry, SyncPageItem};
    use crate::infrastructure::persistence::{
        SqliteConversationRepo, SqliteMessageRepo, in_memory_im_provider, sqlite_init_schema,
    };
    use flare_im_core_protocol::common::{
        Message, MessageContent, TextContent, message_content::Content,
    };
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let mut stores = in_memory_im_provider();
    stores.messages = Arc::new(SqliteMessageRepo::new(pool.clone()));
    stores.conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    let make_applier = || {
        let bus = EventBus::new();
        SyncApplyUseCase::new(
            &crate::runtime::executor::PlatformClock,
            crate::infrastructure::protocol::wire::sync::SYNC_RECORD_CODEC,
            stores.store_ports(),
            bus.clone(),
            EventDeduper::new(Some(32)),
            NotificationInboundPipeline::new(
                Arc::new(NotificationHandlerRegistry::new()),
                MessageDeduper::new(Some(32)),
                bus,
            ),
        )
    };
    let response = SyncPage {
        conversation_id: "conv-1".into(),
        max_conversation_seq: 1,
        entries: vec![SyncPageEntry {
            conversation_seq: 1,
            item: SyncPageItem::Message(Message {
                server_id: "server-1".into(),
                client_msg_id: "client-1".into(),
                conversation_id: "conv-1".into(),
                channel_id: "group-1".into(),
                conversation_type: flare_im_core_protocol::common::ConversationType::Group as i32,
                sender_id: "u2".into(),
                conversation_seq: 1,
                content: Some(MessageContent {
                    content: Some(Content::Text(TextContent {
                        text: "hello".into(),
                        mentions: vec![flare_im_core_protocol::common::Mention {
                            r#type: flare_im_core_protocol::common::MentionType::User as i32,
                            user_id: "u1".into(),
                            ..Default::default()
                        }],
                    })),
                }),
                ..Default::default()
            }),
        }],
        ..Default::default()
    };
    sqlx::query("CREATE TRIGGER reject_projection BEFORE UPDATE OF mention_count ON conversations WHEN NEW.mention_count > OLD.mention_count BEGIN SELECT RAISE(ABORT, 'projection unavailable'); END")
            .execute(&pool).await.unwrap();
    make_applier()
        .apply_single_conversation_page("conv-1", "u1", 0, &response, InboundDelivery::Live)
        .await
        .expect_err("projection failure reaches the sync caller");
    assert!(stores.messages.get("server-1").await.unwrap().is_some());
    let failed = stores.conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!((failed.unread_count, failed.mention_count), (0, 0));
    assert!(
        !failed
            .ext
            .contains_key(crate::domain::EXT_MESSAGE_PROJECTION)
    );
    sqlx::query("DROP TRIGGER reject_projection")
        .execute(&pool)
        .await
        .unwrap();
    let applier = make_applier();
    let applied = applier
        .apply_single_conversation_page("conv-1", "u1", 0, &response, InboundDelivery::Live)
        .await
        .unwrap();
    assert_eq!(applied.max_seq, 1);
    let committed = stores.conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!((committed.unread_count, committed.mention_count), (1, 1));
    // A server snapshot cannot overwrite the local receipt.
    let mut summary = conversation_summary(1, 0, 0);
    summary.ext.insert(
        crate::domain::EXT_MESSAGE_PROJECTION.into(),
        "[{\"from\":1,\"to\":999}]".into(),
    );
    stores.conversations.save_one(&summary).await.unwrap();
    let merged = stores.conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!(
        merged.ext.get(crate::domain::EXT_MESSAGE_PROJECTION),
        committed.ext.get(crate::domain::EXT_MESSAGE_PROJECTION)
    );
    make_applier()
        .apply_single_conversation_page("conv-1", "u1", 0, &response, InboundDelivery::Live)
        .await
        .unwrap();
    let replayed = stores.conversations.get("conv-1").await.unwrap().unwrap();
    assert_eq!((replayed.unread_count, replayed.mention_count), (1, 1));
}

impl ConversationProjectionApplier {
    pub(crate) async fn apply_messages(
        &self,
        messages: &[IMMessage],
        current_user_id: &str,
    ) -> Result<()> {
        self.apply_messages_with_mode(messages, current_user_id, InboundSource::RealtimePush)
            .await
    }

    pub(crate) async fn apply_synced_messages(
        &self,
        messages: &[IMMessage],
        current_user_id: &str,
    ) -> Result<()> {
        self.apply_messages_with_mode(messages, current_user_id, InboundSource::SyncReplay)
            .await
    }
}
