//! 未读总数：首页快照与 Tab 角标共用的唯一口径。宿主不再自己对会话列表求和。

use crate::domain::conversation::model::ConversationUnreadState;
use crate::domain::{Conversation, ConversationView};

impl ConversationUnreadState {
    pub fn of(conversation: &Conversation) -> Self {
        let mention_me = conversation.mention_me || conversation.mention_count > 0;
        let has_unread = conversation.unread_count > 0;
        Self {
            unread_count: conversation.unread_count,
            mention_count: conversation.mention_count,
            mention_me,
            last_read_seq: conversation.last_read_seq,
            max_seq: conversation.max_seq,
            has_unread,
            needs_attention: has_unread && mention_me,
        }
    }
}

/// 一个会话计入未读总数的条数：
///
/// - 已归档会话不计入：它不在首页列表里，角标也不该替它叫。
/// - 免打扰会话只计入「@我」的条数（不超过它的未读数）：免打扰挡的是普通消息，
///   点名到我的仍要叫；没有 @ 就一条都不计。列表行里它照旧显示自己的未读数。
/// - 其余会话计入全部未读。
///
/// 「@我」取本地投影的 `mention_count`；只有 `mention_me` 标记而计数为 0 时按 1 条计。
pub fn unread_counted_in_total(conversation: &Conversation) -> u32 {
    unread_contribution(
        conversation.is_archived,
        conversation.is_muted,
        conversation.unread_count,
        conversation.mention_count,
        conversation.mention_me,
    )
}

impl ConversationView {
    pub fn unread_counted_in_total(&self) -> u32 {
        unread_contribution(
            self.is_archived,
            self.is_muted,
            self.unread_count,
            self.mention_count,
            self.mention_me,
        )
    }
}

fn unread_contribution(
    is_archived: bool,
    is_muted: bool,
    unread_count: u32,
    mention_count: u32,
    mention_me: bool,
) -> u32 {
    if is_archived {
        return 0;
    }
    if !is_muted {
        return unread_count;
    }
    mention_count.max(u32::from(mention_me)).min(unread_count)
}

/// 全部会话的未读总数（[`unread_counted_in_total`] 之和）。调用方传入完整列表，
/// 不能是截断后的首屏，否则总数会随首屏条数变化。
pub fn total_unread<'a, I>(conversations: I) -> u64
where
    I: IntoIterator<Item = &'a Conversation>,
{
    conversations
        .into_iter()
        .map(|conversation| u64::from(unread_counted_in_total(conversation)))
        .sum()
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/conversation/policy/unread_total/tests.rs"]
mod tests;
