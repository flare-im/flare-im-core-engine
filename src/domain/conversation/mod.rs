pub mod model;
pub(crate) mod policy;

pub use crate::domain::conversation::model::ConversationUnreadState;
pub use crate::domain::conversation::model::id::*;
pub use crate::domain::conversation::model::identity::{
    ConversationIdRewrite, ConversationIdentityService, USER_INBOX_PREFIX, is_user_inbox,
    user_inbox_id, user_inbox_owner,
};
pub use crate::domain::conversation::model::read_position::ReadPosition;
pub use crate::domain::conversation::policy::local_clear::{
    EXT_LOCAL_CLEARED_THROUGH_SEQ, filter_messages_after_clear, local_cleared_through_seq,
    message_visible_after_clear, set_local_cleared_through_seq, sync_visibility_floor,
};
pub use crate::domain::conversation::policy::message_projection::{
    EXT_MESSAGE_PROJECTION, MessageProjectionReceipt, copy_message_projection,
    message_projection_coverage, message_projection_matches, message_projection_receipt,
    preserve_message_projection, projected_business_type,
};
pub(crate) use crate::domain::conversation::policy::message_projection::{
    clamp_summary_credits, reconcile_projection_receipt_for_read,
};
pub use crate::domain::conversation::policy::read::ConversationReadService;
pub(crate) use crate::domain::conversation::policy::read::{pending_read_seq, set_read_intent};
pub use crate::domain::conversation::policy::summary_merge::{
    merge_authoritative_user_settings, merge_incoming_conversation_summary, preserve_local_remark,
    preserve_local_single_chat_channel,
};
pub use crate::domain::conversation::policy::tombstone::{
    CONVERSATION_TOMBSTONE_KEY_PREFIX, ConversationTombstone, PENDING_TOMBSTONE_CLEARS_KEY,
    clear_conversation_membership_revoked, conversation_tombstone_key,
    encode_conversation_tombstone, encode_pending_tombstone_clears,
    mark_conversation_membership_revoked, parse_conversation_tombstone,
    parse_pending_tombstone_clears, read_conversation_tombstone, stamp_tombstone_floor,
    tombstone_blocks_message, tombstone_blocks_summary,
};
pub(crate) use crate::domain::conversation::policy::unread_total::{
    conversation_prefs, withdraw_recalled_unread,
};
pub use crate::domain::conversation::policy::unread_total::{
    total_unread, unread_counted_in_total,
};
pub(crate) use model::ConversationReadDecision;

pub mod port;
