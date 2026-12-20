//! 浏览器 / 联调用内存 IM 仓储（Message + Conversation + PendingSend）。

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;

use super::StoreProvider;
use super::empty_stores::MemorySyncCursorStore;
use super::{MemoryPendingSendStore, MemoryUserProfileStore};
#[path = "../memory_message_rows.rs"]
mod memory_message_rows;
use crate::domain::message::model::ReactionEntry;
use crate::domain::{Conversation, IMMessage};
use crate::domain::{
    ConversationReader, ConversationWriter, EditApplyResult, MessageReader, MessageStore,
    MessageWriter, OperationApplyResult, RetentionEventKind, advance_message_event,
    apply_retention_event, encode_plugin_message_state, enforce_retention_visibility,
    mark_outgoing_message_read, merge_authoritative_user_settings,
    merge_incoming_conversation_summary, merge_message_event_state,
    message_attribute_seq, retention_hides_content, validate_plugin_shared_state,
    write_message_mark, write_plugin_message_state, write_plugin_shared_state,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::protocol::wire::content::{
    decode_content_bytes, decoded_content_to_elem,
};
use flare_im_core_protocol::common::{
    MessageRetentionPolicy, MessageRetentionState, MessageStatus,
};
use flare_im_plugin_sdk_protocol::state::{SharedState, SharedStateOrder};
use flare_im_plugin_sdk_protocol::ui::PluginMessageState;
use memory_message_rows::MemoryMessageRows;

mod convergence;
mod conversation;
mod message;
mod outgoing;
mod search;

pub use conversation::MemoryConversationStore;
use conversation::clear_retained_conversation_preview;
pub use message::MemoryMessageStore;
pub use outgoing::MemoryOutgoingStore;

struct MemoryStores {
    pending: Arc<MemoryPendingSendStore>,
    user_profiles: Arc<MemoryUserProfileStore>,
    conversations: Arc<MemoryConversationStore>,
    messages: Arc<MemoryMessageStore>,
    cursors: Arc<MemorySyncCursorStore>,
    outgoing: Arc<MemoryOutgoingStore>,
}

fn memory_stores() -> MemoryStores {
    let pending = Arc::new(MemoryPendingSendStore::new());
    let user_profiles = Arc::new(MemoryUserProfileStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());
    let messages = Arc::new(MemoryMessageStore::with_conversations(
        conversations.clone(),
    ));
    let cursors = Arc::new(MemorySyncCursorStore::new());
    let outgoing = Arc::new(MemoryOutgoingStore::new(messages.clone(), pending.clone()));
    MemoryStores {
        pending,
        user_profiles,
        conversations,
        messages,
        cursors,
        outgoing,
    }
}

pub(crate) fn host_cache() -> crate::extension::storage::cache::StorageCache {
    let MemoryStores {
        pending,
        user_profiles,
        conversations,
        messages,
        cursors,
        outgoing,
    } = memory_stores();
    crate::extension::storage::cache::StorageCache {
        messages,
        conversations,
        pending_reader: pending.clone(),
        pending_writer: pending,
        cursors,
        outgoing,
        profiles_reader: user_profiles.clone(),
        profiles_writer: user_profiles,
    }
}

pub fn in_memory_im_provider() -> StoreProvider {
    let MemoryStores {
        pending,
        user_profiles,
        conversations,
        messages,
        cursors,
        outgoing,
    } = memory_stores();
    StoreProvider {
        plugin_commands: None,
        plugin_consents: None,
        plugin_bundle_storage: None,
        messages,
        conversations,
        conversation_participants: None,
        cursors,
        timeline_coverage: Arc::new(super::MemoryTimelineCoverageStore::new()),
        outgoing: Some(outgoing),
        pending_send_reader: Some(pending.clone()),
        pending_send_writer: Some(pending),
        upload_manifest_store: None,
        media_cache_store: None,
        media_cache_invalidation: None,
        #[cfg(target_arch = "wasm32")]
        sent_picture_cache: None,
        #[cfg(target_arch = "wasm32")]
        copy_image_account: None,
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: Some(user_profiles.clone()),
        user_profiles_writer: Some(user_profiles),
        extension_records: Some(Arc::new(
            super::memory_extension_records::MemoryExtensionRecords::default(),
        )),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/persistence/memory_im/tests.rs"]
mod tests;
