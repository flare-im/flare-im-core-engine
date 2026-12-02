//! 视图刷新计划：事件落到哪些打开中的视图、各自怎么重读，以及会话列表的键控增量。

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::application::queries::timeline::timeline_window::json_changed;
use crate::domain::people::event::NameChange;
use crate::domain::{
    ConversationView, HomeTimelineSnapshot, IMMessage, ViewDelta, ViewDeltaKind, ViewDeltaOp,
    ViewSnapshot, ViewUpdate, ViewUpdateKind,
};
use crate::events::{ConversationEvent, MessageEvent, SdkEvent, SyncNotify};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ViewRefreshTarget {
    All,
    Conversations(HashSet<String>),
}

impl ViewRefreshTarget {
    pub(crate) fn conversation(conversation_id: &str) -> Self {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() {
            return Self::All;
        }
        Self::Conversations([conversation_id.to_string()].into_iter().collect())
    }

    pub(crate) fn conversations<'a>(ids: impl IntoIterator<Item = &'a String>) -> Self {
        let ids = ids
            .into_iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect::<HashSet<_>>();
        if ids.is_empty() {
            Self::All
        } else {
            Self::Conversations(ids)
        }
    }

    pub(crate) fn matches_timeline(&self, conversation_id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Conversations(ids) => ids.contains(conversation_id),
        }
    }

    pub(crate) fn merge(&mut self, other: ViewRefreshTarget) {
        if matches!(self, Self::All) {
            return;
        }
        match other {
            Self::All => *self = Self::All,
            Self::Conversations(other_ids) => {
                if let Self::Conversations(ids) = self {
                    ids.extend(other_ids);
                }
            }
        }
    }
}

pub(crate) fn merge_target(slot: &mut Option<ViewRefreshTarget>, other: Option<ViewRefreshTarget>) {
    match (slot.as_mut(), other) {
        (Some(target), Some(other)) => target.merge(other),
        (None, Some(other)) => *slot = Some(other),
        _ => {}
    }
}

/// 事件涉及的一条消息：服务端 id 或客户端 id；`conversation_id` 为空时（发送失败）匹配任何视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MessageRef {
    pub(crate) conversation_id: Option<String>,
    pub(crate) message_id: String,
}

impl MessageRef {
    pub(crate) fn matches(&self, message: &IMMessage) -> bool {
        message.server_id == self.message_id || message.client_msg_id == self.message_id
    }
}

#[derive(Default)]
pub(crate) struct ViewRefreshPlan {
    /// 新消息（推送、同步、本机发送的乐观行）。
    pub(crate) live: Vec<IMMessage>,
    /// 事件涉及的消息：只重读窗口里的这几行。
    pub(crate) rows: Vec<MessageRef>,
    /// 在窗口的 seq 范围内重读。
    pub(crate) reread: Option<ViewRefreshTarget>,
    /// 只换会话摘要。
    pub(crate) headers: Option<ViewRefreshTarget>,
    /// 名字变了的人：只重读他们发出的行与以他们命名的会话。
    pub(crate) names: NameChange,
    pub(crate) refresh_conversation_lists: bool,
}

impl ViewRefreshPlan {
    pub(crate) fn merge(&mut self, other: ViewRefreshPlan) {
        self.live.extend(other.live);
        for reference in other.rows {
            if !self.rows.contains(&reference) {
                self.rows.push(reference);
            }
        }
        merge_target(&mut self.reread, other.reread);
        merge_target(&mut self.headers, other.headers);
        self.names.merge(other.names);
        self.refresh_conversation_lists |= other.refresh_conversation_lists;
    }

    pub(crate) fn names(change: NameChange) -> Self {
        Self {
            names: change,
            ..Self::default()
        }
    }

    pub(crate) fn lists_only() -> Self {
        Self {
            refresh_conversation_lists: true,
            ..Self::default()
        }
    }

    pub(crate) fn reread(target: ViewRefreshTarget) -> Self {
        Self {
            reread: Some(target),
            refresh_conversation_lists: true,
            ..Self::default()
        }
    }

    /// 只重读这些消息；没有可用的 id 时退化为在窗口的 seq 范围内重读该会话。
    pub(crate) fn rows(conversation_id: Option<&str>, message_ids: &[&str]) -> Self {
        let rows = message_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(|message_id| MessageRef {
                conversation_id: conversation_id
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string),
                message_id: message_id.to_string(),
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Self::reread(
                conversation_id
                    .map(ViewRefreshTarget::conversation)
                    .unwrap_or(ViewRefreshTarget::All),
            );
        }
        Self {
            rows,
            refresh_conversation_lists: true,
            ..Self::default()
        }
    }
}

pub(crate) fn view_refresh_plan(event: &SdkEvent) -> Option<ViewRefreshPlan> {
    match event {
        SdkEvent::Message(event) => Some(message_refresh_plan(event)),
        SdkEvent::Conversation(event) => Some(conversation_refresh_plan(event)),
        SdkEvent::Sync(SyncNotify::Finished { .. } | SyncNotify::ResyncNeeded { .. }) => {
            Some(ViewRefreshPlan::reread(ViewRefreshTarget::All))
        }
        _ => None,
    }
}

pub(crate) fn message_refresh_plan(event: &MessageEvent) -> ViewRefreshPlan {
    match event {
        MessageEvent::Received { message } => ViewRefreshPlan {
            live: vec![message.as_ref().clone()],
            refresh_conversation_lists: true,
            ..ViewRefreshPlan::default()
        },
        MessageEvent::ReceivedBatch { messages } => ViewRefreshPlan {
            live: messages.clone(),
            refresh_conversation_lists: true,
            ..ViewRefreshPlan::default()
        },
        MessageEvent::SendAck { ack } => {
            ViewRefreshPlan::rows(Some(&ack.conversation_id), &[&ack.client_msg_id])
        }
        MessageEvent::SendFailed { client_msg_id, .. } => {
            ViewRefreshPlan::rows(None, &[client_msg_id])
        }
        MessageEvent::Recalled {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::Edited {
            conversation_id,
            server_msg_id,
        }
        | MessageEvent::ReactionChanged {
            conversation_id,
            server_msg_id,
            ..
        } => ViewRefreshPlan::rows(Some(conversation_id), &[server_msg_id]),
        MessageEvent::Deleted {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::RetentionScheduled {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::RetentionExpired {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::RetentionPurged {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::Pinned {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::Unpinned {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::Marked {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::Unmarked {
            conversation_id,
            event,
        } => ViewRefreshPlan::rows(Some(conversation_id), &[&event.server_msg_id]),
        MessageEvent::PluginStateChanged {
            conversation_id,
            message_id,
            ..
        } => ViewRefreshPlan::rows(Some(conversation_id), &[message_id]),
        MessageEvent::ReadSummariesChanged {
            conversation_id,
            message_ids,
        } => ViewRefreshPlan::rows(
            Some(conversation_id),
            &message_ids.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
        // 已读回执改的是本人消息的回执投影，涉及的行不止一条，也不带全 id：在窗口范围内重读。
        MessageEvent::ReadReceipt {
            conversation_id, ..
        }
        | MessageEvent::Custom {
            conversation_id, ..
        } => ViewRefreshPlan::reread(ViewRefreshTarget::conversation(conversation_id)),
        // 正在输入、在线状态不改时间线的行。
        MessageEvent::Typing { .. }
        | MessageEvent::TypingAggregate { .. }
        | MessageEvent::PresenceChanged { .. } => ViewRefreshPlan::lists_only(),
    }
}

pub(crate) fn conversation_refresh_plan(event: &ConversationEvent) -> ViewRefreshPlan {
    match event {
        ConversationEvent::Synced { conversation_ids } => {
            ViewRefreshPlan::reread(ViewRefreshTarget::conversations(conversation_ids))
        }
        ConversationEvent::Deleted { conversation_id } => {
            ViewRefreshPlan::reread(ViewRefreshTarget::conversation(conversation_id))
        }
        ConversationEvent::Created { conversation_id }
        | ConversationEvent::Updated { conversation_id }
        | ConversationEvent::UnreadCountChanged {
            conversation_id, ..
        } => ViewRefreshPlan {
            headers: Some(ViewRefreshTarget::conversation(conversation_id)),
            refresh_conversation_lists: true,
            ..ViewRefreshPlan::default()
        },
    }
}

pub(crate) fn conversation_list_view_update(
    view_id: &str,
    revision: u64,
    old: &HomeTimelineSnapshot,
    new: &HomeTimelineSnapshot,
) -> Option<ViewUpdate> {
    let ops = keyed_delta_ops(&old.conversations, &new.conversations, |conversation| {
        conversation.conversation_id.trim().to_string()
    });
    let Some(ops) = ops.filter(|_| old.freshness == new.freshness) else {
        return Some(ViewUpdate {
            view_id: view_id.to_string(),
            revision,
            kind: ViewUpdateKind::Snapshot,
            snapshot: Some(ViewSnapshot::ConversationList(new.clone())),
            delta: None,
        });
    };
    let side_changed =
        old.total_unread != new.total_unread || json_changed(&old.sync_state, &new.sync_state);
    if ops.is_empty() && !side_changed {
        return None;
    }
    Some(ViewUpdate {
        view_id: view_id.to_string(),
        revision,
        kind: ViewUpdateKind::Delta,
        snapshot: None,
        delta: Some(ViewDelta::ConversationList {
            ops,
            total_unread: new.total_unread,
            sync_state: new.sync_state.clone(),
        }),
    })
}

pub(crate) fn keyed_delta_ops(
    old: &[ConversationView],
    new: &[ConversationView],
    key: impl Fn(&ConversationView) -> String,
) -> Option<Vec<ViewDeltaOp>> {
    let mut old_by_key: HashMap<String, (usize, Value)> = HashMap::with_capacity(old.len());
    for (index, item) in old.iter().enumerate() {
        let key = key(item);
        if key.is_empty() {
            return None;
        }
        let value = serde_json::to_value(item).ok()?;
        old_by_key.insert(key, (index, value));
    }

    let mut new_by_key = HashSet::with_capacity(new.len());
    let mut ops = Vec::new();
    for (index, item) in new.iter().enumerate() {
        let key = key(item);
        if key.is_empty() {
            return None;
        }
        let value = serde_json::to_value(item).ok()?;
        new_by_key.insert(key.clone());
        match old_by_key.get(&key) {
            None => ops.push(ViewDeltaOp {
                op: ViewDeltaKind::Insert,
                key,
                index: index as u32,
                from_index: None,
                item: Some(item.clone()),
            }),
            Some((old_index, old_value)) => {
                if *old_index != index {
                    ops.push(ViewDeltaOp {
                        op: ViewDeltaKind::Move,
                        key: key.clone(),
                        index: index as u32,
                        from_index: Some(*old_index as u32),
                        item: None,
                    });
                }
                if old_value != &value {
                    ops.push(ViewDeltaOp {
                        op: ViewDeltaKind::Update,
                        key,
                        index: index as u32,
                        from_index: None,
                        item: Some(item.clone()),
                    });
                }
            }
        }
    }

    for (key, (index, _)) in old_by_key {
        if !new_by_key.contains(&key) {
            ops.push(ViewDeltaOp {
                op: ViewDeltaKind::Remove,
                key,
                index: index as u32,
                from_index: None,
                item: None,
            });
        }
    }

    Some(ops)
}
