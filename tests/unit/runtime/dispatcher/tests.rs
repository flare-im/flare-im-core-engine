use super::{
    Dispatcher, EventPayload, contiguous_message_seq, detect_outgoing_seq_regressions,
    first_internal_gap_after_from, gap_after_contiguous, is_waterline_ping,
};
use super::{
    SEQ_REPAIR_IDLE_TTL_MS, SEQ_REPAIR_MAX_BACKOFF_MS, SEQ_REPAIR_MAX_TRACKED_CONVERSATIONS,
    SeqRepairState, WATERLINE_ATTR_CONVERSATION_ID_CAMEL, WATERLINE_ATTR_KIND,
    WATERLINE_ATTR_MAX_SEQ_CAMEL, attr_non_empty, attr_u64, prune_seq_repair_state,
    seq_repair_backoff_ms, seq_repair_gap_after,
};
use crate::application::commands::notification::{
    NotificationHandlerRegistry, NotificationInboundPipeline,
};
use crate::application::commands::{EventDeduper, MessageDeduper, SyncApplyUseCase};
use crate::domain::IMMessage;
use crate::domain::sync::port::SessionSyncRunner;
use crate::domain::{
    ConversationReader, ConversationWriter, MessageReader, MessageStore, MessageWriter,
    PendingSendReader, PendingSendVo, PendingSendWriter, SyncCursorReader, SyncCursorVo,
    SyncCursorWriter,
};
use crate::error::Result;
use crate::events::{EventBus, MessageEvent, SdkEvent};
use crate::extension::metrics::MetricsRecorder;
use crate::extension::storage::StoreProvider;
use crate::infrastructure::persistence::memory_im::MemoryConversationStore;
use crate::infrastructure::protocol::DownlinkPayload;
use crate::infrastructure::transport::socket::PacketSender;
use crate::runtime::session::CurrentUserIdStore;
use crate::runtime::{ReliableSendQueue, ReliableSendQueueConfig};
use async_trait::async_trait;
use flare_im_core_protocol::common::event::Payload as ProtoEventPayload;
use flare_im_core_protocol::common::{
    ConversationUpdateEvent, Event, EventEnvelope, MessageDeleteEvent, MessageRecallEvent,
    SendAccepted, SendAck, SendAckDurability, send_ack,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{Mutex, Notify, RwLock};
use tokio::time::{Duration, timeout};

fn test_notification_pipeline(bus: EventBus) -> NotificationInboundPipeline {
    test_notification_pipeline_with_deduper(bus, MessageDeduper::new(Some(64)))
}

fn test_notification_pipeline_with_deduper(
    bus: EventBus,
    message_deduper: MessageDeduper,
) -> NotificationInboundPipeline {
    NotificationInboundPipeline::new(
        Arc::new(NotificationHandlerRegistry::new()),
        message_deduper,
        bus,
    )
}

fn accepted_ack(
    client_msg_id: &str,
    conversation_id: &str,
    server_msg_id: &str,
    conversation_seq: u64,
) -> SendAck {
    SendAck {
        client_msg_id: client_msg_id.to_string(),
        conversation_id: conversation_id.to_string(),
        result: Some(send_ack::Result::Accepted(SendAccepted {
            server_msg_id: server_msg_id.to_string(),
            conversation_seq,
            server_time: 0,
            durability: SendAckDurability::Persisted as i32,
        })),
        ..Default::default()
    }
}

fn accepted_server_msg_id(ack: &SendAck) -> Option<&str> {
    match ack.result.as_ref() {
        Some(send_ack::Result::Accepted(accepted)) => Some(accepted.server_msg_id.as_str()),
        _ => None,
    }
}

struct RecordingSessionSyncRunner {
    message_sync_calls: Mutex<Vec<String>>,
    notify: Notify,
}

impl RecordingSessionSyncRunner {
    fn new() -> Self {
        Self {
            message_sync_calls: Mutex::new(Vec::new()),
            notify: Notify::new(),
        }
    }

    async fn message_sync_calls(&self) -> Vec<String> {
        self.message_sync_calls.lock().await.clone()
    }
}

struct BlockingSessionSyncRunner {
    message_sync_calls: Mutex<Vec<String>>,
    notify: Notify,
    release_first: Notify,
}

impl BlockingSessionSyncRunner {
    fn new() -> Self {
        Self {
            message_sync_calls: Mutex::new(Vec::new()),
            notify: Notify::new(),
            release_first: Notify::new(),
        }
    }

    async fn message_sync_calls(&self) -> Vec<String> {
        self.message_sync_calls.lock().await.clone()
    }
}

impl SessionSyncRunner for BlockingSessionSyncRunner {
    fn request_message_sync(
        &self,
        conversation_id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let conversation_id = conversation_id.to_string();
        Box::pin(async move {
            let call_index = {
                let mut calls = self.message_sync_calls.lock().await;
                calls.push(conversation_id);
                calls.len()
            };
            self.notify.notify_one();
            if call_index == 1 {
                self.release_first.notified().await;
            }
            Ok(())
        })
    }

    fn request_message_sync_from_seq(
        &self,
        conversation_id: &str,
        last_seq: u64,
        _limit: i32,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let call = format!("{conversation_id}:{last_seq}");
        Box::pin(async move {
            self.message_sync_calls.lock().await.push(call);
            self.notify.notify_one();
            Ok(())
        })
    }

    fn send_read_ack(
        &self,
        _conversation_id: &str,
        _read_seq: u64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }

    fn request_participants_sync(
        &self,
        _conversation_id: &str,
        _limit: i32,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<Vec<crate::domain::ConversationParticipant>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
}

impl SessionSyncRunner for RecordingSessionSyncRunner {
    fn request_message_sync(
        &self,
        conversation_id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let conversation_id = conversation_id.to_string();
        Box::pin(async move {
            self.message_sync_calls.lock().await.push(conversation_id);
            self.notify.notify_one();
            Ok(())
        })
    }

    fn request_message_sync_from_seq(
        &self,
        conversation_id: &str,
        last_seq: u64,
        _limit: i32,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        let call = format!("{conversation_id}:{last_seq}");
        Box::pin(async move {
            self.message_sync_calls.lock().await.push(call);
            self.notify.notify_one();
            Ok(())
        })
    }

    fn send_read_ack(
        &self,
        _conversation_id: &str,
        _read_seq: u64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }

    fn request_participants_sync(
        &self,
        _conversation_id: &str,
        _limit: i32,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<Vec<crate::domain::ConversationParticipant>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
}

struct MemoryPendingSendStore {
    data: Mutex<Vec<PendingSendVo>>,
}

impl MemoryPendingSendStore {
    fn new() -> Self {
        Self {
            data: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl PendingSendReader for MemoryPendingSendStore {
    async fn get(&self, client_msg_id: &str) -> Result<Option<PendingSendVo>> {
        let data = self.data.lock().await;
        Ok(data
            .iter()
            .find(|entry| entry.client_msg_id == client_msg_id)
            .cloned())
    }

    async fn list(&self) -> Result<Vec<PendingSendVo>> {
        Ok(self.data.lock().await.clone())
    }
}

#[async_trait]
impl PendingSendWriter for MemoryPendingSendStore {
    async fn push(&self, entry: PendingSendVo) -> Result<()> {
        self.data.lock().await.push(entry);
        Ok(())
    }

    async fn pop(&self, client_msg_id: &str) -> Result<Option<PendingSendVo>> {
        let mut data = self.data.lock().await;
        let pos = data
            .iter()
            .position(|entry| entry.client_msg_id == client_msg_id);
        Ok(pos.map(|index| data.remove(index)))
    }
}

struct MemoryMessageStore {
    data: RwLock<HashMap<String, IMMessage>>,
    fail_saves: bool,
    history_reads: AtomicUsize,
}

impl MemoryMessageStore {
    fn new() -> Self {
        Self {
            data: RwLock::new(HashMap::new()),
            fail_saves: false,
            history_reads: AtomicUsize::new(0),
        }
    }

    /// Store that rejects all incoming writes.
    fn failing() -> Self {
        Self {
            data: RwLock::new(HashMap::new()),
            fail_saves: true,
            history_reads: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl MessageReader for MemoryMessageStore {
    async fn get(&self, message_id: &str) -> Result<Option<IMMessage>> {
        Ok(self.data.read().await.get(message_id).cloned())
    }

    async fn get_by_client_msg_id(&self, client_msg_id: &str) -> Result<Option<IMMessage>> {
        Ok(self
            .data
            .read()
            .await
            .values()
            .find(|message| message.client_msg_id == client_msg_id)
            .cloned())
    }

    async fn get_local_unsent(&self, conversation_id: &str) -> Result<Vec<IMMessage>> {
        let mut rows = self
            .data
            .read()
            .await
            .values()
            .filter(|m| m.conversation_id == conversation_id && m.is_local_unsent_for_timeline())
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by(IMMessage::compare_for_latest_window_desc);
        Ok(rows)
    }

    async fn get_by_conversation(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.history_reads.fetch_add(1, Ordering::Relaxed);
        let bound = if before_seq == 0 {
            u64::MAX
        } else {
            before_seq
        };
        let mut messages = self
            .data
            .read()
            .await
            .values()
            .filter(|message| {
                message.conversation_id == conversation_id
                    && message.conversation_seq > 0
                    && message.conversation_seq < bound
            })
            .cloned()
            .collect::<Vec<_>>();
        messages.sort_by(|left, right| {
            right
                .conversation_seq
                .cmp(&left.conversation_seq)
                .then_with(|| right.created_at.cmp(&left.created_at))
        });
        messages.truncate(limit as usize);
        Ok(messages)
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
impl MessageWriter for MemoryMessageStore {
    async fn save_batch(&self, messages: &[IMMessage]) -> Result<()> {
        if self.fail_saves {
            return Err(crate::error::CoreSdkError::general_error(
                "simulated persist failure",
            ));
        }
        let mut data = self.data.write().await;
        for message in messages {
            let key = if !message.server_id.is_empty() {
                message.server_id.clone()
            } else {
                message.client_msg_id.clone()
            };
            data.insert(key, message.clone());
        }
        Ok(())
    }

    async fn save_one(&self, message: &IMMessage) -> Result<()> {
        self.save_batch(std::slice::from_ref(message)).await
    }

    async fn update_status(
        &self,
        message_id: &str,
        status: crate::domain::message::model::MessageStatus,
    ) -> Result<u64> {
        if let Some(message) = self.data.write().await.get_mut(message_id) {
            message.status = status;
            return Ok(1);
        }
        Ok(0)
    }

    async fn update_content(&self, _message_id: &str, _new_content: Vec<u8>) -> Result<bool> {
        Ok(false)
    }

    async fn delete(&self, message_id: &str) -> Result<()> {
        self.data.write().await.remove(message_id);
        Ok(())
    }

    async fn rewrite_conversation_id(
        &self,
        from_conversation_id: &str,
        to_conversation_id: &str,
    ) -> Result<u64> {
        let from = from_conversation_id.trim();
        let to = to_conversation_id.trim();
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(0);
        }
        let mut count = 0;
        for message in self.data.write().await.values_mut() {
            if message.conversation_id == from {
                message.conversation_id = to.to_string();
                count += 1;
            }
        }
        Ok(count)
    }

    async fn update_after_ack(&self, client_msg_id: &str, message: &IMMessage) -> Result<()> {
        let mut data = self.data.write().await;
        data.remove(client_msg_id);
        data.insert(message.server_id.clone(), message.clone());
        Ok(())
    }
}

impl MessageStore for MemoryMessageStore {}

struct NoopSyncCursorStore;
struct CursorAtSeqStore {
    last_seq: u64,
}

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

#[async_trait]
impl SyncCursorReader for CursorAtSeqStore {
    async fn get_conversation_cursor(
        &self,
        user_id: &str,
        conversation_id: &str,
    ) -> Result<Option<SyncCursorVo>> {
        Ok(Some(SyncCursorVo {
            user_id: user_id.to_string(),
            conversation_id: conversation_id.to_string(),
            last_seq: self.last_seq,
            synced_at: 0,
        }))
    }

    async fn get_raw(&self, _key: &str) -> Result<Option<String>> {
        Ok(None)
    }
}

#[async_trait]
impl SyncCursorWriter for CursorAtSeqStore {
    async fn save_conversation_cursor(&self, _cursor: &SyncCursorVo) -> Result<()> {
        Ok(())
    }

    async fn save_raw(&self, _key: &str, _cursor: &str) -> Result<()> {
        Ok(())
    }
}

#[path = "tests/acknowledgements.rs"]
mod acknowledgements;
#[path = "tests/convergence.rs"]
mod convergence;
#[path = "tests/inbound.rs"]
mod inbound;
#[path = "tests/media_cache.rs"]
mod media_cache;
#[path = "tests/projection.rs"]
mod projection;
#[path = "tests/recall_unread.rs"]
mod recall_unread;
#[path = "tests/waterline.rs"]
mod waterline;
