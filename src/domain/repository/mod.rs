pub(crate) mod plugin_command_repository;
pub use plugin_command_repository::{
    MAX_TERMINAL_ERROR_CODES, PluginCommand, PluginCommandRecord, PluginCommandScope,
    PluginCommandStore,
};
pub(crate) mod plugin_consent_repository;
pub use plugin_consent_repository::{PluginConsent, PluginConsentScope, PluginConsentStore};
pub(crate) mod plugin_bundle_storage_repository;
pub use plugin_bundle_storage_repository::{
    PluginBundleStorage, PluginBundleStorageScope, bundle_storage_cost, bundle_storage_fits,
    valid_bundle_storage_key,
};
mod sync_cursor_repository;
mod user_repository;

pub use crate::domain::conversation::port::participants::ConversationParticipantStore;
pub use crate::domain::conversation::port::store::{
    ConversationReader, ConversationStore, ConversationWriter, MemberKey,
};
pub use crate::domain::media::port::cache::MediaCacheStore;
pub use crate::domain::media::port::cache_admin::MediaCacheAdmin;
pub use crate::domain::media::port::download::UserFileDownloadStore;
pub use crate::domain::media::port::manifest::UploadManifestStore;
pub use crate::domain::message::port::outbox::{
    OutgoingSendStore, PendingSendReader, PendingSendWriter,
};
pub use crate::domain::message::port::store::{
    EditApplyResult, MessageReader, MessageStore, MessageWriter, OperationApplyResult,
};
pub use crate::domain::message::port::store::{
    RetentionEventKind, advance_message_event, apply_retention_event, encode_plugin_message_state,
    enforce_retention_visibility, merge_message_event_state, message_attribute_seq,
    retention_hides_content, validate_plugin_shared_state, write_message_mark,
    write_plugin_message_state, write_plugin_shared_state,
};
pub use crate::domain::timeline::port::TimelineCoverageStore;
pub use sync_cursor_repository::{SyncCursorReader, SyncCursorStore, SyncCursorWriter};
pub use user_repository::{UserReader, UserWriter};

pub(crate) use crate::domain::message::port::store::mark_outgoing_message_read;
