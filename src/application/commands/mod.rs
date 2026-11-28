//! 写侧（Command）：发送、撤回、会话写操作、入站收敛、同步应用与同步引擎。
//!
//! 写操作经可靠发件箱与存储端口完成；同步应用在各领域提交后发布事件。

pub mod capability_host;
mod conversation;
pub(crate) mod conversation_local;
pub(crate) mod event_deduper;
pub(crate) mod inbound;
pub(crate) mod incoming_message_converger;
pub(crate) mod local_identity_repair;
pub(crate) mod media;
mod message;
pub(crate) mod message_deduper;
pub mod notification;
pub mod plugin_file_inputs;
mod plugin_file_sessions;
pub(crate) mod plugin_shared_state;
pub(crate) mod plugin_state_refetch;
pub(crate) mod plugin_viewer_schedule;
pub(crate) mod profile;
pub mod push;
pub(crate) mod read_summaries;
mod recall_message;
mod send_message;
pub(crate) mod sync;

pub use conversation::ConversationCommandUseCase;
pub use conversation_local::ConversationLocalLifecycle;
pub(crate) use event_deduper::{EventClaim, EventDeduper, EventReservation};
pub(crate) use incoming_message_converger::IncomingMessageConverger;
pub(crate) use local_identity_repair::LocalIdentityRepairService;
pub(crate) use message::{ForwardableCards, MessageDraftRouting, run_forward};
pub use message::{MessageMutationUseCase, MessageSendUseCase};
pub(crate) use message::{SendDurability, SendMedia};
pub(crate) use message_deduper::MessageDeduper;
pub(crate) use plugin_file_sessions::PluginFileSessions;
pub(crate) use plugin_shared_state::{PluginSharedStateOutcome, apply_plugin_shared_state};
pub(crate) use plugin_state_refetch::{PluginStateRefetch, RemoteMessageLookup};
pub(crate) use read_summaries::ReadSummaryService;
pub use recall_message::RecallMessageCommand;
pub use send_message::SendMessageCommand;
pub use sync::SyncApplyUseCase;
pub(crate) use sync::local_message_sync_start_seq;
