use crate::domain::Conversation;
use crate::domain::{SeqRange, TimelineCoverage};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// Business label for a locally materialized conversation shell.
pub fn projected_business_type(message: &crate::domain::IMMessage) -> &str {
    let conv_type = message.conversation_type;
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

#[derive(Default)]
pub struct MessageProjectionReceipt {
    pub ranges: Vec<SeqRange>,
    pub materialized_seq: u64,
    pub summary_max_seq: u64,
    pub summary_unread_credit: u32,
    pub summary_mention_credit: u32,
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

/// Clamp summary credits against the conversation's current counts and read watermark.
pub(crate) fn clamp_summary_credits(
    receipt: &mut MessageProjectionReceipt,
    conversation: &Conversation,
) {
    if conversation.unread_count == 0 || conversation.last_read_seq >= receipt.summary_max_seq {
        receipt.summary_unread_credit = 0;
        receipt.summary_mention_credit = 0;
        return;
    }
    let max_remaining = u32::try_from(
        receipt
            .summary_max_seq
            .saturating_sub(conversation.last_read_seq),
    )
    .unwrap_or(u32::MAX);
    receipt.summary_unread_credit = receipt
        .summary_unread_credit
        .min(conversation.unread_count)
        .min(max_remaining);
    receipt.summary_mention_credit = receipt
        .summary_mention_credit
        .min(conversation.mention_count)
        .min(max_remaining);
}

/// Reconcile a persisted projection receipt after the read watermark or unread count changes
/// outside message-batch projection (for example local `mark_read` or remote read receipts).
pub(crate) fn reconcile_projection_receipt_for_read(conversation: &mut Conversation) -> Result<()> {
    if !conversation.ext.contains_key(EXT_MESSAGE_PROJECTION) {
        return Ok(());
    }
    let mut receipt = message_projection_receipt(conversation)?;
    clamp_summary_credits(&mut receipt, conversation);
    let value = serde_json::to_string(&receipt)
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
    conversation.ext.insert(EXT_MESSAGE_PROJECTION.into(), value);
    Ok(())
}

fn covered_seq_count_above(ranges: &[SeqRange], floor: u64) -> u32 {
    let coverage = TimelineCoverage::from_ranges(ranges.to_vec());
    let total: u64 = coverage
        .ranges()
        .iter()
        .filter_map(|range| {
            if range.to <= floor {
                return None;
            }
            let start = range.from.max(floor.saturating_add(1));
            Some(range.to.saturating_sub(start).saturating_add(1))
        })
        .fold(0u64, u64::saturating_add);
    u32::try_from(total).unwrap_or(u32::MAX)
}

/// Keep local completion ranges and update the bounded summary credit watermark
/// `(summary_max_seq, summary_unread_credit, summary_mention_credit)` when an
/// authoritative summary is merged.
pub fn preserve_message_projection(
    local: Option<&Conversation>,
    summary: Option<&Conversation>,
    merged: &mut Conversation,
) {
    merged.ext.remove(EXT_MESSAGE_PROJECTION);
    let previous = local.and_then(|c| c.ext.get(EXT_MESSAGE_PROJECTION));
    if let Some(value) = previous {
        merged
            .ext
            .insert(EXT_MESSAGE_PROJECTION.into(), value.clone());
    }
    let accepts_summary =
        summary.is_some_and(|summary| local.is_none_or(|c| summary.max_seq > c.max_seq));
    let needs_new_receipt =
        accepts_summary && (merged.unread_count > 0 || merged.mention_count > 0);
    if previous.is_none() && !needs_new_receipt {
        return;
    }
    let Ok(mut receipt) = local.map_or_else(
        || Ok(MessageProjectionReceipt::default()),
        message_projection_receipt,
    ) else {
        return;
    };
    if let Some(local) = local {
        clamp_summary_credits(&mut receipt, local);
    }
    if let Some(summary) = summary.filter(|_| accepts_summary) {
        receipt.summary_max_seq = receipt.summary_max_seq.max(summary.max_seq);
        if merged.unread_count == 0 || merged.last_read_seq >= receipt.summary_max_seq {
            receipt.summary_unread_credit = 0;
            receipt.summary_mention_credit = 0;
        } else {
            let (materialized_unread, materialized_mentions) = match local {
                Some(local) if merged.last_read_seq == local.last_read_seq => {
                    let covered = covered_seq_count_above(&receipt.ranges, merged.last_read_seq);
                    (
                        local
                            .unread_count
                            .saturating_sub(receipt.summary_unread_credit)
                            .min(covered),
                        local
                            .mention_count
                            .saturating_sub(receipt.summary_mention_credit)
                            .min(covered),
                    )
                }
                _ => (0, 0),
            };
            receipt.summary_unread_credit = merged.unread_count.saturating_sub(materialized_unread);
            receipt.summary_mention_credit =
                merged.mention_count.saturating_sub(materialized_mentions);
        }
    }
    clamp_summary_credits(&mut receipt, merged);
    if let Ok(value) = serde_json::to_string(&receipt) {
        merged.ext.insert(EXT_MESSAGE_PROJECTION.into(), value);
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/conversation/policy/message_projection/tests.rs"]
mod tests;
