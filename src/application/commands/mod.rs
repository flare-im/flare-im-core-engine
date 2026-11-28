//! 写侧（Command）：发送、撤回、会话写操作、入站收敛、同步应用与同步引擎。
//!
//! 写操作经 EventBus / ReliableQueue 与 Repository 完成；同步引擎（`sync_engine`）
//! 负责任务抽象与编排，各同步任务（`sync_task`）在其上执行。

pub mod capability_host;
mod conversation;
pub(crate) mod conversation_local;
pub(crate) mod event_deduper;
pub(crate) mod inbound;
pub(crate) mod incoming_message_converger;
pub(crate) mod local_identity_repair;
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
mod sync;
pub mod sync_engine;

pub use conversation::ConversationCommandUseCase;
pub use conversation_local::{
    ConversationLocalLifecycle, LocalConversationClearResult, LocalConversationVisibility,
};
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
pub(crate) use read_summaries::{ReadReceiptTransport, ReadSummaryService};
pub use recall_message::RecallMessageCommand;
pub use send_message::SendMessageCommand;
pub use sync::SyncApplyUseCase;
pub(crate) use sync::local_message_sync_start_seq;
pub use sync_engine::{
    ApplyOutcome, AttentionRegistry, AttentionState, ConvergeTarget, ConvergenceDriver,
    ConvergencePriority, ConvergenceScheduler, ConvergenceTarget, ConversationSettingsSync,
    ConversationSummarySync, ConversationUserSettingsPatch, DeviceGlobalSyncPoint,
    DeviceGlobalSyncPointStore, DomainCursor, DomainDelta, DomainId, DomainItem, DomainPhase,
    DrainReport, LaneSpec, RouteReport, SessionSyncRunner, StartupClass, SyncContext, SyncDomain,
    SyncDomainRegistry, SyncFailurePolicy, SyncManager, SyncMode, SyncPhase, SyncProgress,
    SyncReason, SyncResult, SyncRunContext, SyncScope, SyncTask, SyncTaskResult, SyncTrigger,
    SyncVisibility, watermark_provably_clean,
};
