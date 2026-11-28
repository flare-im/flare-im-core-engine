use crate::domain::{Conversation, ConversationReadDecision};

pub struct ConversationReadService;

const READ_INTENT: &str = "_local.pendingReadSeq";

pub(crate) fn pending_read_seq(row: &Conversation) -> Option<u64> {
    row.ext.get(READ_INTENT)?.parse().ok().filter(|n| *n > 0)
}

pub(crate) fn set_read_intent(row: &mut Conversation, seq: Option<u64>) {
    if let Some(seq) = seq {
        row.ext.insert(READ_INTENT.into(), seq.to_string());
    } else {
        row.ext.remove(READ_INTENT);
    }
}

impl ConversationReadService {
    pub fn plan_mark_read(
        &self,
        current: &Conversation,
        local_max_seq: u64,
        requested_read_seq: u64,
    ) -> ConversationReadDecision {
        // 会话摘要 max_seq 可能滞后于本地消息表；已读位点应对齐两者中的较大值。
        let effective_max_seq = local_max_seq
            .max(current.max_seq)
            .max(current.last_read_seq);
        let target_read_seq = requested_read_seq.min(effective_max_seq);
        let next_read_seq = target_read_seq
            .max(current.last_read_seq)
            .min(effective_max_seq);
        let unread_count = if next_read_seq >= effective_max_seq {
            0
        } else {
            current.unread_count
        };
        ConversationReadDecision {
            unread_count,
            next_read_seq,
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/conversation/policy/read/tests.rs"]
mod tests;
