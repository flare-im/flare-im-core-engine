//! Shared cache contracts for durable host storage adapters.

use std::sync::Arc;

use async_trait::async_trait;

use crate::domain::{
    Conversation, ConversationReader, ConversationStore, IMMessage, MessageSearchQuery,
    MessageStore, PendingSendReader, PendingSendVo, PendingSendWriter, SyncCursorStore, UserReader,
    UserWriter,
};
use crate::error::Result;

/// Message-row recovery and projection operations for a write-through adapter.
#[async_trait]
pub trait MessageCache: MessageStore {
    async fn restore_missing_messages(&self, messages: Vec<IMMessage>);
    /// Confirm rows only after the adapter has durably stored them, then evict older
    /// reloadable rows. Call with no IDs to trim after a durable read.
    async fn prune_persisted_messages(&self, confirmed_ids: &[String], limit: usize);
    async fn missing_message_ids(&self, ids: &[String]) -> Vec<String>;
    async fn outgoing_read_updates(
        &self,
        conversation_id: &str,
        sender_user_id: &str,
        read_seq: u64,
    ) -> Vec<IMMessage>;
    async fn search_visible(
        &self,
        query: &MessageSearchQuery,
        conversations: &dyn ConversationReader,
    ) -> Result<Vec<IMMessage>>;
    /// Merge one disjoint page from the durable host, keeping the query's top results.
    /// Hot cache rows take precedence and must already have been searched.
    async fn merge_search_page(
        &self,
        query: &MessageSearchQuery,
        conversations: &dyn ConversationReader,
        results: &mut Vec<IMMessage>,
        rows: Vec<IMMessage>,
    ) -> Result<()>;
}

/// Apply a committed conversation snapshot to the hot cache.
#[async_trait]
pub trait ConversationCache: ConversationStore {
    async fn install_staged_previews(&self, committed: Vec<Conversation>);
    async fn install_persisted_conversation(
        &self,
        id: &str,
        row: Option<Conversation>,
    ) -> Result<()>;
    async fn restore_local_snapshot(&self, conversations: &[Conversation]) -> Result<()>;
}

/// A transaction owned by the host adapter. It persists the message, its
/// conversation summary and its outbox entry or removal as one write.
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait OutgoingPersistence: Send + Sync {
    async fn commit(
        &self,
        message: IMMessage,
        summary: Conversation,
        pending: Option<PendingSendVo>,
    ) -> Result<()>;
}

/// Stage a reliable send or confirmation and publish cache rows after commit.
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub trait OutgoingCache: Send + Sync {
    async fn commit_through(
        &self,
        message: &IMMessage,
        pending: Option<&PendingSendVo>,
        persistence: &dyn OutgoingPersistence,
    ) -> Result<bool>;
}

/// Components of one write-through cache. The message and conversation
/// projections, outbox and reliable send share the same local transaction.
pub struct StorageCache {
    pub messages: Arc<dyn MessageCache>,
    pub conversations: Arc<dyn ConversationCache>,
    pub pending_reader: Arc<dyn PendingSendReader>,
    pub pending_writer: Arc<dyn PendingSendWriter>,
    pub cursors: Arc<dyn SyncCursorStore>,
    pub outgoing: Arc<dyn OutgoingCache>,
    pub profiles_reader: Arc<dyn UserReader>,
    pub profiles_writer: Arc<dyn UserWriter>,
}
