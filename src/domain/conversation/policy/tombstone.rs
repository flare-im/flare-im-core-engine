//! Account-local conversation deletion tombstone and anti-resurrection floor.
//!
//! When a conversation is deleted locally, its row and messages are purged, but the visibility
//! floor and membership-revocation state must survive so stale summaries, historical sync pages,
//! and late messages cannot resurrect deleted history or departed conversations.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::conversation::policy::local_clear::{
    local_cleared_through_seq, set_local_cleared_through_seq,
};
use crate::domain::link::port::Clock;
use crate::domain::{Conversation, SyncCursorStore};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// Raw cursor-store key prefix for per-conversation tombstones.
pub const CONVERSATION_TOMBSTONE_KEY_PREFIX: &str = "conv_tombstone:";
/// Raw cursor-store key tracking pending `clear_history_through_seq` uploads for deleted rows.
pub const PENDING_TOMBSTONE_CLEARS_KEY: &str = "conv_tombstone_pending_clears";

/// Local anti-resurrection tombstone stored in the account's cursor store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationTombstone {
    /// Highest seq known at deletion time; messages in `1..=deleted_through_seq` stay hidden.
    pub deleted_through_seq: u64,
    /// True when reporting `clear_history_through_seq` to the server failed or ran offline.
    pub pending_server_clear: bool,
    /// True when membership in this conversation was revoked locally or remotely; blocks shell
    /// recreation from late messages or stale projections until membership is restored.
    pub membership_revoked: bool,
    /// Epoch milliseconds when this tombstone was recorded.
    pub deleted_at_ms: u64,
}

pub fn conversation_tombstone_key(conversation_id: &str) -> String {
    format!("{CONVERSATION_TOMBSTONE_KEY_PREFIX}{conversation_id}")
}

pub fn parse_conversation_tombstone(raw: Option<&str>) -> Option<ConversationTombstone> {
    let text = raw.map(str::trim).filter(|text| !text.is_empty())?;
    serde_json::from_str::<ConversationTombstone>(text).ok()
}

pub fn encode_conversation_tombstone(tombstone: &ConversationTombstone) -> Result<String> {
    serde_json::to_string(tombstone)
        .map_err(|error| CoreSdkError::localized(ErrorCode::DatabaseError, error.to_string()))
}

pub fn parse_pending_tombstone_clears(raw: Option<&str>) -> BTreeMap<String, u64> {
    let Some(text) = raw.map(str::trim).filter(|text| !text.is_empty()) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, u64>>(text).unwrap_or_default()
}

pub fn encode_pending_tombstone_clears(map: &BTreeMap<String, u64>) -> Result<String> {
    serde_json::to_string(map)
        .map_err(|error| CoreSdkError::localized(ErrorCode::DatabaseError, error.to_string()))
}

/// Returns true when an incoming summary must NOT revive the tombstoned conversation.
pub fn tombstone_blocks_summary(tombstone: &ConversationTombstone, summary_max_seq: u64) -> bool {
    tombstone.membership_revoked || summary_max_seq <= tombstone.deleted_through_seq
}

/// Returns true when an incoming message must NOT be materialized or revive the conversation.
pub fn tombstone_blocks_message(tombstone: &ConversationTombstone, conversation_seq: u64) -> bool {
    tombstone.membership_revoked
        || (conversation_seq > 0 && conversation_seq <= tombstone.deleted_through_seq)
}

/// Stamps the preserved visibility floor onto a revived or reopened conversation row.
pub fn stamp_tombstone_floor(conversation: &mut Conversation, deleted_through_seq: u64) {
    if deleted_through_seq == 0 {
        return;
    }
    let floor = local_cleared_through_seq(&conversation.ext)
        .max(conversation.visible_after_seq)
        .max(deleted_through_seq);
    set_local_cleared_through_seq(&mut conversation.ext, floor);
    conversation.visible_after_seq = floor;
    conversation.last_read_seq = conversation.last_read_seq.max(floor);
    conversation.max_seq = conversation.max_seq.max(floor);
}

/// Reads the persisted tombstone for a conversation from the account cursor store.
pub async fn read_conversation_tombstone(
    cursors: &dyn SyncCursorStore,
    conversation_id: &str,
) -> Result<Option<ConversationTombstone>> {
    let key = conversation_tombstone_key(conversation_id);
    let raw = cursors.get_raw(&key).await?;
    Ok(parse_conversation_tombstone(raw.as_deref()))
}

/// Marks membership revoked without advancing `deleted_through_seq` (orthogonal to B-08 delete).
pub async fn mark_conversation_membership_revoked(
    clock: &dyn Clock,
    cursors: &dyn SyncCursorStore,
    conversation_id: &str,
) -> Result<ConversationTombstone> {
    let existing = read_conversation_tombstone(cursors, conversation_id).await?;
    let deleted_through_seq = existing
        .as_ref()
        .map_or(0, |tombstone| tombstone.deleted_through_seq);
    let tombstone = ConversationTombstone {
        deleted_through_seq,
        pending_server_clear: existing
            .as_ref()
            .is_some_and(|tombstone| tombstone.pending_server_clear),
        membership_revoked: true,
        deleted_at_ms: existing
            .as_ref()
            .filter(|tombstone| tombstone.deleted_through_seq > 0 && tombstone.deleted_at_ms > 0)
            .map_or_else(|| clock.now_ms(), |tombstone| tombstone.deleted_at_ms),
    };
    let key = conversation_tombstone_key(conversation_id);
    let encoded = encode_conversation_tombstone(&tombstone)?;
    cursors.save_raw(&key, &encoded).await?;
    Ok(tombstone)
}

/// Clears `membership_revoked` on rejoin while preserving any non-zero B-08 delete watermark.
pub async fn clear_conversation_membership_revoked(
    cursors: &dyn SyncCursorStore,
    conversation_id: &str,
) -> Result<Option<u64>> {
    let Some(mut tombstone) = read_conversation_tombstone(cursors, conversation_id).await? else {
        return Ok(None);
    };
    if !tombstone.membership_revoked {
        return Ok(None);
    }
    tombstone.membership_revoked = false;
    let key = conversation_tombstone_key(conversation_id);
    if tombstone.deleted_through_seq > 0 || tombstone.pending_server_clear {
        let encoded = encode_conversation_tombstone(&tombstone)?;
        cursors.save_raw(&key, &encoded).await?;
    } else {
        cursors.save_raw(&key, "").await?;
    }
    Ok(Some(tombstone.deleted_through_seq))
}
