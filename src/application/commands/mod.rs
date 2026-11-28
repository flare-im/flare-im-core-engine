//! 写侧（Command）：发送、撤回、会话写操作、入站收敛、同步应用与同步引擎。
//!
//! 写操作经可靠发件箱与存储端口完成；同步应用在各领域提交后发布事件。

pub(crate) mod conversation;
pub(crate) mod extension;
pub(crate) mod media;
pub(crate) mod message;
pub mod notification;
pub(crate) mod people;
pub(crate) mod sync;

pub(crate) use crate::application::commands::conversation::conversation_display::{
    ConversationDisplayProjectionApplier, ConversationDisplaySnapshot, resolve_display_name,
};
pub use crate::application::commands::conversation::conversation_local::ConversationLocalLifecycle;
pub(crate) use crate::application::commands::conversation::conversation_projection::ConversationProjectionApplier;
pub(crate) use crate::application::commands::conversation::read_summaries::ReadSummaryService;
pub(crate) use crate::application::commands::extension::plugin_file_sessions::PluginFileSessions;
pub(crate) use crate::application::commands::extension::plugin_shared_state::{
    PluginSharedStateOutcome, apply_plugin_shared_state,
};
pub(crate) use crate::application::commands::extension::plugin_state_refetch::{
    PluginStateRefetch, RemoteMessageLookup,
};
pub(crate) use crate::application::commands::message::inbound::incoming_message_converger::IncomingMessageConverger;
pub(crate) use crate::application::commands::message::inbound::local_identity_repair::LocalIdentityRepairService;
pub(crate) use crate::application::commands::message::inbound::message_deduper::MessageDeduper;
pub use crate::application::commands::people::participant_display::ParticipantDisplayProjectionApplier;
pub(crate) use crate::application::commands::sync::apply::event_deduper::{
    EventClaim, EventDeduper, EventReservation,
};
pub use conversation::ConversationCommandUseCase;
pub(crate) use message::{ForwardableCards, MessageDraftRouting, run_forward};
pub use message::{MessageMutationUseCase, MessageSendUseCase};
pub(crate) use message::{SendDurability, SendMedia};
pub use sync::SyncApplyUseCase;
pub(crate) use sync::local_message_sync_start_seq;
