//! Application layer.
//!
//! `commands` holds the write side (send, recall, conversation writes, inbound
//! convergence, sync apply and the sync engine); `queries` holds the read side
//! (query parameters and the local read-model projections).

pub mod commands;
pub mod queries;

pub use commands::notification::{
    InboundDelivery, InboundNotificationView, NotificationDispatchReport, NotificationHandleResult,
    NotificationHandler, NotificationHandlerRegistry, NotificationPreviewProvider,
    NotificationPreviewText,
};
pub use commands::sync_task::{
    ConversationSettingsSyncTask, ConversationsSyncTask, KeyEventsSyncTask, MessagesSyncTask,
    ReadStatesSyncTask,
};
pub use commands::{
    ConversationLocalLifecycle, LocalConversationClearResult, LocalConversationVisibility,
    RecallMessageCommand, SendMessageCommand, SyncProtocolAdapter,
};
pub use queries::{
    ConversationDisplayProjectionApplier, ConversationDisplaySnapshot, GetConversationQuery,
    GetConversationsQuery, GetMessagesQuery, ParticipantDisplayProjectionApplier,
    SearchMessagesQuery, UserProfileProjectionApplier, resolve_display_name,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InboundSource {
    RealtimePush,
    SyncReplay,
}
