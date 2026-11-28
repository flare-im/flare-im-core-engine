//! Application layer.
//!
//! `commands` holds the write side (send, recall, conversation writes, inbound
//! convergence, sync apply and the sync engine); `queries` holds the read side
//! (query parameters and the local read-model projections).

pub mod commands;
pub mod queries;

pub use commands::ConversationLocalLifecycle;
pub use commands::ParticipantDisplayProjectionApplier;
pub use commands::notification::NotificationHandlerRegistry;
pub use queries::{
    GetConversationQuery, GetConversationsQuery, GetMessagesQuery, SearchMessagesQuery,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InboundSource {
    RealtimePush,
    SyncReplay,
}
