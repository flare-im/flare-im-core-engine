use super::*;
use crate::extension::storage::cache::{OutgoingCache, OutgoingPersistence};

/// 完整内存 IM 仓储（Web production runtime 默认路径）。
/// Shared commit path for the volatile provider and write-through browser storage.
pub struct MemoryOutgoingStore {
    messages: Arc<MemoryMessageStore>,
    pending: Arc<MemoryPendingSendStore>,
}

impl MemoryOutgoingStore {
    pub fn new(messages: Arc<MemoryMessageStore>, pending: Arc<MemoryPendingSendStore>) -> Self {
        Self { messages, pending }
    }

    /// Publish the new cache rows only after the backing transaction has completed.
    pub async fn commit_with<F, Fut>(
        &self,
        message: &IMMessage,
        entry: Option<&crate::domain::PendingSendVo>,
        persist: F,
    ) -> Result<bool>
    where
        F: FnOnce(IMMessage, Conversation) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        if let Some(entry) = entry {
            entry.validate_message(message)?;
        }
        let mut rows = self.messages.data.write().await;
        let mut conversations = self.messages.conversations.data.write().await;
        let mut materialized = self
            .messages
            .conversations
            .materialized_max_seq
            .write()
            .await;
        let mut pending = self.pending.data.write().await;
        let confirmed = rows
            .client_rows(&message.client_msg_id)
            .map(|(_, row)| row)
            .find(|row| {
                row.conversation_id == message.conversation_id
                    && row.sender_id == message.sender_id
                    && !row.local_state.is_local
                    && row.conversation_seq > 0
            });
        if entry.is_some() && confirmed.is_some() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "message already confirmed",
            ));
        }
        let newer = confirmed.filter(|row| {
            message.local_state.failed || row.conversation_seq > message.conversation_seq
        });
        let applied = newer.is_none();
        let msg = newer.cloned().unwrap_or_else(|| {
            MemoryMessageStore::merged_outgoing(&rows, &message.client_msg_id, message)
        });
        let key = MemoryMessageStore::storage_key(&msg);
        let mut conversation = conversations
            .get(&msg.conversation_id)
            .cloned()
            .or_else(|| crate::domain::ConversationIdentityService::outgoing_conversation(&msg))
            .unwrap_or_else(|| Conversation::from_conversation_id(msg.conversation_id.clone()));
        let seq = msg.conversation_seq;
        let ts = if seq > 0 && msg.created_at > 0 {
            msg.created_at
        } else if seq > 0 && msg.client_created_at > 0 {
            msg.client_created_at
        } else {
            msg.timeline_sort_ts()
        };
        if seq > conversation.max_seq
            || ((seq == 0 || seq == conversation.max_seq)
                && ts >= conversation.last_message_at.unwrap_or_default())
            || conversation.last_message_id.as_deref() == Some(&msg.client_msg_id)
        {
            conversation.last_message_id = Some(key.clone());
            conversation.last_message_at = Some(ts);
            conversation.last_sender_id = Some(msg.sender_id.clone());
            conversation.last_message_preview = msg.text_for_storage();
            clear_retained_conversation_preview(&mut conversation, &msg);
        }
        if conversation.business_type.is_empty() {
            conversation.business_type = crate::domain::projected_business_type(&msg).into();
        }
        if !conversations.contains_key(&msg.conversation_id) {
            conversation.created_at = ts;
        }
        conversation.updated_at = conversation.updated_at.max(ts);
        conversation.updated_at_ts = Some(conversation.updated_at_ts.unwrap_or_default().max(ts));
        conversation.max_seq = conversation.max_seq.max(seq);
        persist(msg.clone(), conversation.clone()).await?;
        MemoryMessageStore::remove_conflicting_client_msg_rows(
            &mut rows,
            &msg.client_msg_id,
            &key,
            &msg.conversation_id,
            &msg.sender_id,
        );
        rows.insert(key, msg);
        conversations.insert(message.conversation_id.clone(), conversation);
        if seq > 0 {
            let current = materialized
                .entry(message.conversation_id.clone())
                .or_default();
            *current = (*current).max(seq);
        }
        match entry {
            Some(entry) => pending.insert(entry.clone()),
            None => {
                pending.remove(&message.client_msg_id);
            }
        }
        Ok(applied)
    }
}

#[async_trait]
impl crate::domain::OutgoingSendStore for MemoryOutgoingStore {
    fn survives_restart(&self) -> bool {
        false
    }

    async fn enqueue_send(
        &self,
        message: &IMMessage,
        entry: &crate::domain::PendingSendVo,
    ) -> Result<()> {
        self.commit_with(message, Some(entry), |_, _| async { Ok(()) })
            .await
            .map(|_| ())
    }
    async fn complete_send(&self, message: &IMMessage) -> Result<bool> {
        self.commit_with(message, None, |_, _| async { Ok(()) })
            .await
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
impl OutgoingCache for MemoryOutgoingStore {
    async fn commit_through(
        &self,
        message: &IMMessage,
        pending: Option<&crate::domain::PendingSendVo>,
        persistence: &dyn OutgoingPersistence,
    ) -> Result<bool> {
        self.commit_with(message, pending, |message, summary| {
            persistence.commit(message, summary, pending.cloned())
        })
        .await
    }
}
