//! 未读总数：首页快照与 Tab 角标共用的唯一口径。宿主不再自己对会话列表求和。

use flare_im_notify_rules::{BadgeInput, ConversationKind, ConversationPrefs, badge_weight};

use crate::domain::conversation::model::{ConversationType, ConversationUnreadState};
use crate::domain::{Conversation, ConversationView, IMMessage, MessageStatus, notify_all};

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

/// 一个会话计入未读总数的条数：角标口径只在规则 crate 写一次（[`badge_weight`]），这里只取输入。
///
/// - 已归档会话不计入：它不在首页列表里，角标也不该替它叫。
/// - 免打扰、「仅 @我」（含没开「全部消息通知」的超大群）只计入「@我」的条数（不超过它的未读数）；
///   列表行里它照旧显示自己的未读数。
/// - 其余会话计入全部未读。
///
/// 「@我」取本地投影的 `mention_count`；只有 `mention_me` 标记而计数为 0 时按 1 条计。
pub fn unread_counted_in_total(conversation: &Conversation) -> u32 {
    badge_weight(&BadgeInput {
        archived: conversation.is_archived,
        prefs: conversation_prefs(conversation),
        unread: conversation.unread_count,
        mentions: mentions(conversation.mention_count, conversation.mention_me),
    })
}

impl ConversationView {
    pub fn unread_counted_in_total(&self) -> u32 {
        badge_weight(&BadgeInput {
            archived: self.is_archived,
            prefs: prefs_of(
                self.conversation_type,
                self.is_muted,
                self.is_mention_only,
                self.members_count,
                self.notify_all,
            ),
            unread: self.unread_count,
            mentions: mentions(self.mention_count, self.mention_me),
        })
    }
}

/// 会话偏好（提醒与角标共用）：免打扰、仅 @我；成员超过规则 crate 阈值的群没开「全部消息通知」时
/// 也只算 @我。
pub(crate) fn conversation_prefs(conversation: &Conversation) -> ConversationPrefs {
    prefs_of(
        conversation.conversation_type,
        conversation.is_muted,
        conversation.is_mention_only,
        conversation.members_count,
        notify_all(conversation),
    )
}

fn prefs_of(
    conversation_type: ConversationType,
    muted: bool,
    mention_only: Option<bool>,
    members: u32,
    notify_all: bool,
) -> ConversationPrefs {
    // 超大群规则只对群：频道、广播照旧按自己的偏好算。
    let kind = if conversation_type == ConversationType::Group {
        ConversationKind::Group
    } else {
        ConversationKind::Direct
    };
    ConversationPrefs {
        muted,
        mention_only: mention_only.unwrap_or(false),
    }
    .with_large_group(kind, members, notify_all)
}

fn mentions(mention_count: u32, mention_me: bool) -> u32 {
    mention_count.max(u32::from(mention_me))
}

/// 撤回一条计入过未读的消息（别人发的、在已读游标之后、还没撤回过）：会话未读减一，点名到 `user_id`
/// 的同时点名数减一。没计入过的返回 `false`，会话不动。服务端撤回时同样扣掉，下一次摘要同步对得上。
pub(crate) fn withdraw_recalled_unread(
    conversation: &mut Conversation,
    message: &IMMessage,
    user_id: &str,
) -> bool {
    if message.is_recalled
        || message.status == MessageStatus::Recalled
        || message.sender_id() == user_id
        || message.conversation_seq <= conversation.last_read_seq
        || conversation.unread_count == 0
    {
        return false;
    }
    conversation.unread_count -= 1;
    let mentioned = message.mention_all || message.mention_users.iter().any(|id| id == user_id);
    if mentioned && conversation.mention_count > 0 {
        conversation.mention_count -= 1;
        conversation.mention_me = conversation.mention_count > 0;
    }
    true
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
