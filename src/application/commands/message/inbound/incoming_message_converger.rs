use crate::application::ConversationLocalLifecycle;
use crate::application::InboundSource;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use crate::domain::IMMessage;
use crate::domain::ReliableSendQueuePort;
use crate::domain::message::model::SendAck;
use crate::domain::{
    ConversationIdRewrite, ConversationIdentityService, ConversationStore,
    IncomingMessageConvergenceDecision, MessageDeliveryService, MessageStore, SyncCursorStore,
    tombstone_blocks_message,
};
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, SdkEvent};

#[derive(Clone)]
pub(crate) struct IncomingMessageConverger {
    make_ack: fn(&IMMessage) -> SendAck,
    message_store: Arc<dyn MessageStore>,
    conversation_store: Arc<dyn ConversationStore>,
    cursors: Option<Arc<dyn SyncCursorStore>>,
    bus: EventBus,
    reliable_queue: Arc<RwLock<Option<Arc<dyn ReliableSendQueuePort>>>>,
}

impl IncomingMessageConverger {
    pub(crate) fn new(
        make_ack: fn(&IMMessage) -> SendAck,
        message_store: Arc<dyn MessageStore>,
        conversation_store: Arc<dyn ConversationStore>,
        bus: EventBus,
        reliable_queue: Option<Arc<dyn ReliableSendQueuePort>>,
    ) -> Self {
        Self {
            make_ack,
            message_store,
            conversation_store,
            cursors: None,
            bus,
            reliable_queue: Arc::new(RwLock::new(reliable_queue)),
        }
    }

    pub(crate) fn with_cursors(mut self, cursors: Arc<dyn SyncCursorStore>) -> Self {
        self.cursors = Some(cursors);
        self
    }

    pub(crate) fn set_reliable_queue(
        &self,
        reliable_queue: Option<Arc<dyn ReliableSendQueuePort>>,
    ) {
        if let Ok(mut guard) = self.reliable_queue.write() {
            *guard = reliable_queue;
        }
    }

    pub(crate) async fn converge_messages(
        &self,
        current_user_id: &str,
        messages: Vec<IMMessage>,
        source: InboundSource,
    ) -> Result<Vec<IMMessage>> {
        if messages.is_empty() {
            return Ok(messages);
        }
        let (mut messages, rewrites) = canonicalize_incoming_messages(messages, current_user_id);
        for rewrite in rewrites {
            self.apply_identity_rewrite(rewrite).await?;
        }
        for message in &mut messages {
            MessageDeliveryService::normalize_incoming_server_state(message);
            crate::domain::enforce_retention_visibility(message);
        }
        let local_by_client = self.local_by_client_msg_id(&messages).await?;
        let local_by_server = self.local_by_server_id(&messages).await?;
        let ids: HashSet<_> = messages
            .iter()
            .map(|m| m.conversation_id.as_str())
            .collect();
        let ids = ids.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let conversations: HashMap<_, _> = self
            .conversation_store
            .get_stored_many(&ids)
            .await?
            .into_iter()
            .map(|c| (c.conversation_id.clone(), c))
            .collect();
        let tombstones = self.load_tombstones(&ids).await?;
        let mut out = Vec::with_capacity(messages.len());
        for message in messages {
            let local_by_client = trimmed_lookup(&local_by_client, &message.client_msg_id);
            let local_by_server = trimmed_lookup(&local_by_server, &message.server_id);
            let conversation = conversations.get(&message.conversation_id);
            let tombstone = tombstones.get(&message.conversation_id);
            let Some(visible) = Self::message_visibility(&message, conversation, tombstone) else {
                continue;
            };
            match MessageDeliveryService::decide_incoming_message_convergence(
                current_user_id,
                &message,
                local_by_client,
                local_by_server,
            ) {
                IncomingMessageConvergenceDecision::EmitReceived => {
                    if visible {
                        out.push(message);
                    }
                }
                IncomingMessageConvergenceDecision::MergePendingAndAck => {
                    // Live fanout can precede the archive commit. Keep the pending row
                    // and outbox until a gateway receipt or storage-backed sync confirms it.
                    if source == InboundSource::RealtimePush {
                        continue;
                    }
                    let ack = (self.make_ack)(&message);
                    let reliable_queue = self
                        .reliable_queue
                        .read()
                        .ok()
                        .and_then(|guard| guard.clone());
                    if let Some(queue) = reliable_queue {
                        queue.on_ack(ack).await?;
                    } else {
                        let merged = MessageDeliveryService::merge_incoming_as_sent(
                            local_by_client,
                            &message,
                        );
                        self.message_store
                            .update_after_ack(&message.client_msg_id, &merged)
                            .await?;
                        self.bus.emit(SdkEvent::Message(MessageEvent::SendAck {
                            ack: Box::new(ack),
                        }));
                    }
                }
                IncomingMessageConvergenceDecision::DropDuplicate => {
                    let mut message = message;
                    let projected = match conversation {
                        Some(conversation) => {
                            crate::domain::message_projection_coverage(conversation)?
                                .range_containing(message.conversation_seq)
                                .is_some()
                        }
                        None => false,
                    };
                    if let Some(local) = local_by_server {
                        crate::domain::merge_message_event_state(&mut message, local);
                        message.status = message.status.max(local.status);
                        message.is_read |= local.is_read;
                        message.is_recalled |= local.is_recalled;
                        if message.status != local.status
                            || message.retention_state != local.retention_state
                            || message.retention_policy != local.retention_policy
                            || message.encoded_content != local.encoded_content
                            || message.attributes != local.attributes
                            || message.extensions != local.extensions
                        {
                            self.message_store.save_one(&message).await?;
                            self.bus.emit(SdkEvent::Conversation(
                                crate::events::ConversationEvent::Synced {
                                    conversation_ids: vec![message.conversation_id.clone()],
                                },
                            ));
                        }
                    }
                    if visible && !projected {
                        out.push(message);
                    }
                }
            }
        }
        Ok(out)
    }

    async fn load_tombstones(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, crate::domain::ConversationTombstone>> {
        match self.cursors.as_deref() {
            Some(cursors) => ConversationLocalLifecycle::read_tombstones(cursors, ids).await,
            None => Ok(HashMap::new()),
        }
    }

    fn message_visibility(
        message: &IMMessage,
        conversation: Option<&crate::domain::Conversation>,
        tombstone: Option<&crate::domain::ConversationTombstone>,
    ) -> Option<bool> {
        if tombstone
            .is_some_and(|tombstone| tombstone_blocks_message(tombstone, message.conversation_seq))
        {
            return None;
        }
        let floor = conversation
            .map(crate::domain::sync_visibility_floor)
            .unwrap_or_default()
            .max(tombstone.map_or(0, |tombstone| tombstone.deleted_through_seq));
        Some(!message.is_sync_skip() && crate::domain::message_visible_after_clear(message, floor))
    }

    async fn local_by_client_msg_id(
        &self,
        messages: &[IMMessage],
    ) -> Result<HashMap<String, IMMessage>> {
        let ids = unique_non_empty_ids(
            messages
                .iter()
                .map(|message| message.client_msg_id.as_str()),
        );
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        Ok(self
            .message_store
            .get_by_client_msg_ids(&ids)
            .await?
            .into_iter()
            .filter_map(|message| keyed_message(message.client_msg_id.clone(), message))
            .collect())
    }

    async fn local_by_server_id(
        &self,
        messages: &[IMMessage],
    ) -> Result<HashMap<String, IMMessage>> {
        let ids = unique_non_empty_ids(messages.iter().map(|message| message.server_id.as_str()));
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        Ok(self
            .message_store
            .get_by_message_ids(&ids)
            .await?
            .into_iter()
            .filter_map(|message| keyed_message(message.server_id.clone(), message))
            .collect())
    }

    async fn apply_identity_rewrite(&self, rewrite: ConversationIdRewrite) -> Result<()> {
        if rewrite.from == rewrite.to {
            return Ok(());
        }
        let moved = self
            .message_store
            .rewrite_conversation_id(&rewrite.from, &rewrite.to)
            .await?;
        self.conversation_store
            .merge_conversation_identity(&rewrite.from, &rewrite.to)
            .await?;
        if moved > 0 {
            tracing::info!(
                from = %rewrite.from,
                to = %rewrite.to,
                moved,
                "canonicalized single chat conversation identity"
            );
        }
        Ok(())
    }
}

fn canonicalize_incoming_messages(
    messages: Vec<IMMessage>,
    current_user_id: &str,
) -> (Vec<IMMessage>, Vec<ConversationIdRewrite>) {
    let mut seen = HashSet::new();
    let mut rewrites = Vec::new();
    let mut out: Vec<IMMessage> = Vec::with_capacity(messages.len());
    let mut by_server: HashMap<String, usize> = HashMap::new();
    for mut message in messages {
        if let Some(rewrite) = ConversationIdentityService::canonicalize_single_chat_message(
            &mut message,
            current_user_id,
        ) {
            let key = (rewrite.from.clone(), rewrite.to.clone());
            if seen.insert(key) {
                rewrites.push(rewrite);
            }
        }
        if let Some(&index) = by_server.get(&message.server_id) {
            crate::domain::merge_message_event_state(&mut message, &out[index]);
            out[index] = message;
        } else {
            if !message.server_id.trim().is_empty() {
                by_server.insert(message.server_id.clone(), out.len());
            }
            out.push(message);
        }
    }
    (out, rewrites)
}

fn unique_non_empty_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.filter_map(|id| {
        let id = id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            None
        } else {
            Some(id.to_string())
        }
    })
    .collect()
}

fn keyed_message(key: String, message: IMMessage) -> Option<(String, IMMessage)> {
    let key = key.trim();
    if key.is_empty() {
        None
    } else {
        Some((key.to_string(), message))
    }
}

fn trimmed_lookup<'a>(map: &'a HashMap<String, IMMessage>, key: &str) -> Option<&'a IMMessage> {
    let key = key.trim();
    if key.is_empty() { None } else { map.get(key) }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/message/inbound/incoming_message_converger/tests.rs"]
mod tests;
