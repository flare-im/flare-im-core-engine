//! 时间线视图窗口的纯逻辑：窗口状态、两版窗口之间的增量、实时合并与滑动裁剪。
//!
//! 窗口是按时间线顺序（[`IMMessage::compare_for_timeline_asc`]）排列的一段消息行。相邻两行
//! 之间的 seq 由已证实连续区间覆盖；唯一的例外是接在最新时尾部的头部未证实行与待发送行。
//! 增量按行键（[`IMMessage::row_key`]）表达，不带下标：`prepend` / `append` / `upsert` /
//! `remove`，顺序变化前四步表达不了时附 `reorder`（窗口的全部键）。

use std::collections::{HashMap, HashSet};

use crate::domain::{
    ConversationView, IMMessage, TimelineFreshness, TimelineViewSnapshot, ViewDelta,
};

/// 滑动窗口上限：往旧翻超过时从新的一端裁掉（窗口随之脱离最新），往新翻或实时追加超过时
/// 从旧的一端裁掉。
pub(crate) const MAX_TIMELINE_WINDOW_MESSAGES: usize = 2_000;

#[derive(Clone, Debug)]
pub(crate) struct TimelineWindow {
    pub conversation_id: String,
    pub conversation: Option<ConversationView>,
    /// 时间线顺序（旧在前）。
    pub messages: Vec<IMMessage>,
    pub has_older: bool,
    pub attached_to_latest: bool,
    pub anchor_key: Option<String>,
}

impl TimelineWindow {
    pub fn has_newer(&self) -> bool {
        !self.attached_to_latest
    }

    pub fn snapshot(&self, freshness: TimelineFreshness) -> TimelineViewSnapshot {
        TimelineViewSnapshot {
            conversation: self.conversation.clone(),
            messages: self.messages.clone(),
            has_older: self.has_older,
            has_newer: self.has_newer(),
            attached_to_latest: self.attached_to_latest,
            anchor_key: self.anchor_key.clone(),
            freshness: Some(freshness),
        }
    }

    /// 窗口里最小的已分配 seq（待发送行不算）。
    pub fn oldest_seq(&self) -> Option<u64> {
        self.messages
            .iter()
            .map(|message| message.conversation_seq)
            .filter(|seq| *seq > 0)
            .min()
    }

    /// 窗口里最大的已分配 seq（待发送行不算）。
    pub fn newest_seq(&self) -> Option<u64> {
        self.messages
            .iter()
            .map(|message| message.conversation_seq)
            .filter(|seq| *seq > 0)
            .max()
    }

    pub fn keys(&self) -> HashSet<String> {
        self.messages.iter().map(IMMessage::row_key).collect()
    }

    /// 超过上限时从旧的一端裁掉；裁掉了就还有更早的。
    pub fn trim_older_end(&mut self, max: usize) {
        if self.messages.len() > max {
            let overflow = self.messages.len() - max;
            self.messages.drain(..overflow);
            self.has_older = true;
        }
    }

    /// 超过上限时从新的一端裁掉；裁掉了窗口就脱离最新（待发送行一并留在最新那头）。
    pub fn trim_newer_end(&mut self, max: usize) {
        if self.messages.len() > max {
            self.messages.truncate(max);
            self.attached_to_latest = false;
            self.messages.retain(|message| message.conversation_seq > 0);
        }
    }

    fn sort(&mut self) {
        self.messages.sort_by(IMMessage::compare_for_timeline_asc);
    }

    fn is_sorted(&self) -> bool {
        self.messages
            .windows(2)
            .all(|pair| IMMessage::compare_for_timeline_asc(&pair[0], &pair[1]).is_le())
    }
}

/// 两版窗口之间的变化。
#[derive(Debug)]
pub(crate) enum TimelineChange {
    /// 没有任何变化：不推更新，版本号不动。
    None,
    Delta(Box<ViewDelta>),
    /// 增量不划算或无法表达（行全部换掉、行键重复），整体替换。
    Snapshot,
}

/// 哪些保留下来的行要比较内容。窗口只在一头增减行时（往旧、往新、实时追加）保留的行没有变，
/// 不必逐行序列化比较；按 id 重读与范围重读才需要。
pub(crate) enum CompareRows<'a> {
    None,
    Keys(&'a HashSet<String>),
    All,
}

pub(crate) fn timeline_change(
    old: &TimelineWindow,
    new: &TimelineWindow,
    compare: CompareRows<'_>,
) -> TimelineChange {
    let old_keys = old
        .messages
        .iter()
        .map(IMMessage::row_key)
        .collect::<Vec<_>>();
    let new_keys = new
        .messages
        .iter()
        .map(IMMessage::row_key)
        .collect::<Vec<_>>();
    let old_index = old_keys
        .iter()
        .enumerate()
        .map(|(index, key)| (key.as_str(), index))
        .collect::<HashMap<_, _>>();
    let new_set = new_keys.iter().map(String::as_str).collect::<HashSet<_>>();
    if old_index.len() != old_keys.len() || new_set.len() != new_keys.len() {
        return TimelineChange::Snapshot;
    }

    let remove = old_keys
        .iter()
        .filter(|key| !new_set.contains(key.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let retained_old_order = old_keys
        .iter()
        .filter(|key| new_set.contains(key.as_str()))
        .map(String::as_str)
        .collect::<Vec<_>>();
    let is_kept = |index: usize| old_index.contains_key(new_keys[index].as_str());

    let (prepend, append, reorder) = match (
        (0..new_keys.len()).position(is_kept),
        (0..new_keys.len()).rposition(is_kept),
    ) {
        (Some(first), Some(last)) => {
            let prepend = new.messages[..first].to_vec();
            let middle_added = (first..=last)
                .filter(|index| !is_kept(*index))
                .map(|index| new.messages[index].clone())
                .collect::<Vec<_>>();
            let middle_kept = (first..=last)
                .filter(|index| is_kept(*index))
                .map(|index| new_keys[index].as_str())
                .collect::<Vec<_>>();
            let tail = new.messages[last + 1..].to_vec();
            if middle_added.is_empty() && middle_kept == retained_old_order {
                (prepend, tail, None)
            } else {
                let mut append = middle_added;
                append.extend(tail);
                (prepend, append, Some(new_keys.clone()))
            }
        }
        _ if old.messages.is_empty() => (Vec::new(), new.messages.clone(), None),
        _ if new.messages.is_empty() => (Vec::new(), Vec::new(), None),
        // 一行都没留下：整体替换比逐行删加便宜。
        _ => return TimelineChange::Snapshot,
    };

    let upsert = new
        .messages
        .iter()
        .zip(&new_keys)
        .filter_map(|(message, key)| {
            let index = old_index.get(key.as_str())?;
            let should_compare = match &compare {
                CompareRows::None => false,
                CompareRows::Keys(keys) => keys.contains(key),
                CompareRows::All => true,
            };
            (should_compare && row_changed(&old.messages[*index], message)).then(|| message.clone())
        })
        .collect::<Vec<_>>();

    let conversation_changed = json_changed(&old.conversation, &new.conversation);
    let state_changed =
        old.has_older != new.has_older || old.attached_to_latest != new.attached_to_latest;
    if prepend.is_empty()
        && append.is_empty()
        && upsert.is_empty()
        && remove.is_empty()
        && reorder.is_none()
        && !state_changed
        && !conversation_changed
    {
        return TimelineChange::None;
    }
    TimelineChange::Delta(Box::new(ViewDelta::Timeline {
        prepend,
        append,
        upsert,
        remove,
        reorder,
        has_older: new.has_older,
        has_newer: new.has_newer(),
        attached_to_latest: new.attached_to_latest,
        conversation: conversation_changed
            .then(|| new.conversation.clone())
            .flatten(),
    }))
}

/// 发送失败的本机行没有 seq，按发送时间排在时间线原位。一段窗口只收排在 `anchor`（这段最旧的
/// 已确认行，没有时是紧挨在下面的那一行）之后、`before` 之前的；下面已没有历史时不看 `anchor`。
/// 更早的随往旧翻页进来，所以失败行既不占最新一页的名额，也不会贴在窗口顶上。
pub(crate) fn unsent_rows_in_span(
    unsent: Vec<IMMessage>,
    anchor: Option<&IMMessage>,
    has_older: bool,
    before: Option<&IMMessage>,
) -> Vec<IMMessage> {
    unsent
        .into_iter()
        .filter(|row| {
            (!has_older
                || anchor
                    .is_some_and(|anchor| IMMessage::compare_for_timeline_asc(row, anchor).is_ge()))
                && before
                    .is_none_or(|before| IMMessage::compare_for_timeline_asc(row, before).is_lt())
        })
        .collect()
}

/// 并入窗口之下的一页（由新到旧）。已在窗口里的行跳过；返回并入了几行。
pub(crate) fn prepend_older(window: &mut TimelineWindow, older: &[IMMessage]) -> u32 {
    let keys = window.keys();
    let mut rows = older
        .iter()
        .filter(|message| !keys.contains(&message.row_key()))
        .cloned()
        .collect::<Vec<_>>();
    let loaded = rows.len() as u32;
    rows.sort_by(IMMessage::compare_for_timeline_asc);
    rows.append(&mut window.messages);
    window.messages = rows;
    if !window.is_sorted() {
        window.sort();
    }
    loaded
}

/// 并入窗口之上的一页（由旧到新）。已在窗口里的行跳过；返回并入了几行。
pub(crate) fn append_newer(window: &mut TimelineWindow, newer: &[IMMessage]) -> u32 {
    let keys = window.keys();
    let mut loaded = 0;
    for message in newer {
        if !keys.contains(&message.row_key()) {
            window.messages.push(message.clone());
            loaded += 1;
        }
    }
    if !window.is_sorted() {
        window.sort();
    }
    loaded
}

/// 实时消息并入窗口：已在窗口里的行原位更新；接在最新时，不比窗口最旧一行更旧的新行
/// （含待发送行）按时间线顺序并入。脱离最新时只更新已在窗口里的行，新行一律不进。
/// 返回窗口是否变化。
pub(crate) fn merge_live(window: &mut TimelineWindow, incoming: &[IMMessage]) -> bool {
    const LOCAL_KEY_PREFIX: &str = IMMessage::CLIENT_TIMELINE_KEY_PREFIX;
    let mut index_by_key = window
        .messages
        .iter()
        .enumerate()
        .map(|(index, message)| (message.row_key(), index))
        .collect::<HashMap<_, _>>();
    let oldest = window.oldest_seq();
    let mut local_key = String::with_capacity(LOCAL_KEY_PREFIX.len() + 32);
    local_key.push_str(LOCAL_KEY_PREFIX);
    let mut changed = false;
    for message in incoming
        .iter()
        .filter(|message| message.conversation_id.trim() == window.conversation_id)
    {
        let key = message.row_key();
        let index = index_by_key.get(&key).copied().or_else(|| {
            if message.client_msg_id.is_empty() {
                return None;
            }
            local_key.truncate(LOCAL_KEY_PREFIX.len());
            local_key.push_str(&message.client_msg_id);
            let index = index_by_key.get(&local_key).copied()?;
            // A client ID only identifies a pending row for the same sender and conversation.
            if !window.messages[index].matches_local_send(message) {
                return None;
            }
            index_by_key.remove(&local_key);
            index_by_key.insert(key.clone(), index);
            Some(index)
        });
        if let Some(index) = index {
            if row_changed(&window.messages[index], message) {
                window.messages[index] = message.clone();
                changed = true;
            }
            continue;
        }
        if !window.attached_to_latest {
            continue;
        }
        let seq = message.conversation_seq;
        // 窗口之下的行（同步或回填顺带推来的历史）不接到窗口下面：那里可能隔着缺口，
        // 往旧翻页会按区间把它们读进来。
        if seq > 0 && oldest.is_some_and(|oldest| seq < oldest) {
            continue;
        }
        index_by_key.insert(key, window.messages.len());
        window.messages.push(message.clone());
        changed = true;
    }
    if changed && !window.is_sorted() {
        window.sort();
    }
    changed
}

/// 用按 id 重读到的行更新窗口：重读到的行原位替换，`targets` 里没读到的行（已删除或不再可见）
/// 移出窗口。行键之外的排序字段可能变了（发送确认分配了 seq），必要时重排。
pub(crate) fn apply_reread_rows(
    window: &mut TimelineWindow,
    targets: &HashSet<String>,
    rows: &[IMMessage],
    visibility_floor: u64,
) {
    let visible = rows.iter().filter(|message| {
        message.conversation_id.trim() == window.conversation_id
            && (message.conversation_seq == 0 || message.conversation_seq > visibility_floor)
    });
    let fresh = visible
        .clone()
        .map(|message| (message.row_key(), message))
        .collect::<HashMap<_, _>>();
    window.messages.retain_mut(|message| {
        let key = message.row_key();
        if !targets.contains(&key) {
            return true;
        }
        match fresh
            .get(&key)
            .copied()
            .or_else(|| visible.clone().find(|row| message.matches_local_send(row)))
        {
            Some(row) => {
                *message = row.clone();
                true
            }
            None => false,
        }
    });
    if !window.is_sorted() {
        window.sort();
    }
}

fn row_changed(left: &IMMessage, right: &IMMessage) -> bool {
    json_changed(left, right)
}

pub(crate) fn json_changed<T: serde::Serialize>(left: &T, right: &T) -> bool {
    serde_json::to_value(left).ok() != serde_json::to_value(right).ok()
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/queries/timeline/timeline_window/tests.rs"]
mod tests;
