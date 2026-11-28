use crate::domain::Conversation;
use crate::domain::{SeqRange, TimelineCoverage};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// Business label for a locally materialized conversation shell.
pub fn projected_business_type(message: &crate::domain::IMMessage) -> &str {
    let conv_type = crate::domain::conversation::model::ConversationType::from_proto_int(
        message.conversation_type,
    );
    if message.local_state.is_local && !message.channel_id.trim().is_empty() {
        message
            .attributes
            .get("business_type")
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| conv_type.as_str())
    } else if conv_type.is_single_chat_conversation() {
        "single"
    } else {
        "chat"
    }
}

pub const EXT_MESSAGE_PROJECTION: &str = "_local.messageProjectionRanges";

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageProjectionReceipt {
    pub ranges: Vec<SeqRange>,
    pub materialized_seq: u64,
    #[serde(default)]
    pub summary_seq: u64,
}

pub fn message_projection_receipt(conversation: &Conversation) -> Result<MessageProjectionReceipt> {
    let receipt: MessageProjectionReceipt = match conversation.ext.get(EXT_MESSAGE_PROJECTION) {
        Some(value) => serde_json::from_str(value)
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?,
        None => MessageProjectionReceipt::default(),
    };
    if receipt
        .ranges
        .iter()
        .any(|range| range.from == 0 || range.from > range.to)
    {
        return Err(CoreSdkError::localized(
            ErrorCode::DatabaseError,
            "invalid message projection receipt",
        ));
    }
    Ok(receipt)
}

pub fn message_projection_coverage(conversation: &Conversation) -> Result<TimelineCoverage> {
    let mut coverage =
        TimelineCoverage::from_ranges(message_projection_receipt(conversation)?.ranges);
    let floor = conversation
        .last_read_seq
        .max(crate::domain::sync_visibility_floor(conversation));
    if let Some(range) = SeqRange::new(1, floor) {
        coverage.insert(range);
    }
    Ok(coverage)
}

/// Compare only the fields replaced by a message projection.
pub fn message_projection_matches(current: &Conversation, expected: &Conversation) -> bool {
    current.unread_count == expected.unread_count
        && current.last_read_seq == expected.last_read_seq
        && current.max_seq == expected.max_seq
        && current.mention_count == expected.mention_count
        && current.mention_me == expected.mention_me
        && current.last_message_id == expected.last_message_id
        && current.last_sender_id == expected.last_sender_id
        && current.last_message_at == expected.last_message_at
        && current.last_message_preview == expected.last_message_preview
        && current.ext == expected.ext
}

pub fn copy_message_projection(current: &mut Conversation, projected: &Conversation) {
    current.unread_count = projected.unread_count;
    current.last_read_seq = projected.last_read_seq;
    current.max_seq = projected.max_seq;
    current.mention_count = projected.mention_count;
    current.mention_me = projected.mention_me;
    current.last_message_id = projected.last_message_id.clone();
    current.last_sender_id = projected.last_sender_id.clone();
    current.last_message_at = projected.last_message_at;
    current.updated_at_ts = current.updated_at_ts.max(projected.last_message_at);
    current.last_message_preview = projected.last_message_preview.clone();
    current.last_message = projected.last_message.clone();
    current.ext = projected.ext.clone();
}

/// A server summary cannot supply or replace a local completion receipt.
pub fn preserve_message_projection(local: Option<&Conversation>, incoming: &mut Conversation) {
    incoming.ext.remove(EXT_MESSAGE_PROJECTION);
    if let Some(value) = local.and_then(|c| c.ext.get(EXT_MESSAGE_PROJECTION)) {
        let mut value = value.clone();
        if let Some(local) = local
            && (incoming.max_seq > local.max_seq || incoming.last_read_seq > local.last_read_seq)
            && let Ok(mut receipt) = message_projection_receipt(local)
        {
            receipt.summary_seq = receipt.summary_seq.max(
                incoming
                    .last_read_seq
                    .saturating_add(incoming.unread_count as u64),
            );
            value = serde_json::to_string(&receipt).unwrap_or(value);
        }
        incoming.ext.insert(EXT_MESSAGE_PROJECTION.into(), value);
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/conversation/policy/message_projection/tests.rs"]
mod tests;
