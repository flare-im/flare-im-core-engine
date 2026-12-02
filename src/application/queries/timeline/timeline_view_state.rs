//! 宿主侧时间线窗口（`view.timeline.*` 与 `view.updated` 的应用规则）的参考实现。
//!
//! 各平台包里生成的 `TimelineViewState` / `OpenTimeline` 和它一一对应：open 应答之前到的
//! 更新先缓存、open 后重放；版本号跳了就不应用，等快照（`view.timeline.snapshot`）；翻页应答
//! 带着承载这一页的版本号，宿主追到这个版本才算翻完。行键是核心算好的 `timelineKey`。
//! 到达顺序的契约向量在 core-sdk 的 `sdk-spec/golden/view/timeline-arrival.json`，
//! 本实现和各平台实现都对着它测。

use std::collections::{HashMap, HashSet};

use crate::domain::{
    ConversationView, IMMessage, TimelineFreshness, TimelineViewPageResponse, TimelineViewSnapshot,
    ViewDelta, ViewOpenResponse, ViewSnapshot, ViewUpdate, ViewUpdateKind,
};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// 一条更新应用的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineApply {
    Applied,
    /// 版本号跳了（或载荷不是时间线）：不应用，读快照整体替换。
    SnapshotRequired,
    /// 不比已应用的版本新，或不是这个视图的：丢弃。
    Stale,
}

/// 宿主维护的时间线窗口。`Default` 是还没收到 open 应答的状态：这时到的更新先缓存。
#[derive(Clone, Debug, Default)]
pub struct TimelineViewState {
    pub view_id: String,
    pub revision: u64,
    pub rows: Vec<IMMessage>,
    pub has_older: bool,
    pub has_newer: bool,
    pub attached_to_latest: bool,
    pub conversation: Option<ConversationView>,
    pub anchor_key: Option<String>,
    pub freshness: Option<TimelineFreshness>,
    opened: bool,
    /// 见过的最高版本（更新或翻页应答）；比 `revision` 新时要读快照。
    newest: u64,
    early: Vec<ViewUpdate>,
}

fn timeline_snapshot(response: &ViewOpenResponse) -> Result<&TimelineViewSnapshot> {
    match &response.snapshot {
        ViewSnapshot::Timeline(snapshot) => Ok(snapshot),
        ViewSnapshot::ConversationList(_) => Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            format!("view {} is not a timeline view", response.view_id),
        )),
    }
}

impl TimelineViewState {
    /// 某个版本的窗口（已打开）。
    pub fn from_snapshot(
        view_id: impl Into<String>,
        revision: u64,
        snapshot: &TimelineViewSnapshot,
    ) -> Self {
        Self {
            view_id: view_id.into(),
            revision,
            rows: snapshot.messages.clone(),
            has_older: snapshot.has_older,
            has_newer: snapshot.has_newer,
            attached_to_latest: snapshot.attached_to_latest,
            conversation: snapshot.conversation.clone(),
            anchor_key: snapshot.anchor_key.clone(),
            freshness: snapshot.freshness,
            opened: true,
            newest: revision,
            early: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.opened
    }

    /// 已经知道有更新的版本、要读 `view.timeline.snapshot` 追上它。
    pub fn needs_snapshot(&self) -> bool {
        self.opened && self.newest > self.revision
    }

    /// `view.timeline.open` 的应答：建窗口，再按到达顺序重放之前缓存的更新。
    pub fn open(&mut self, response: &ViewOpenResponse) -> Result<()> {
        let snapshot = timeline_snapshot(response)?;
        let early = std::mem::take(&mut self.early);
        *self = Self::from_snapshot(response.view_id.clone(), response.revision, snapshot);
        for update in &early {
            self.receive(update);
        }
        Ok(())
    }

    /// `view.updated` 的一条事件。open 应答之前到的先缓存（返回 `None`）。
    pub fn receive(&mut self, update: &ViewUpdate) -> Option<TimelineApply> {
        if !self.opened {
            self.early.push(update.clone());
            return None;
        }
        if update.view_id != self.view_id {
            return Some(TimelineApply::Stale);
        }
        Some(self.apply(update))
    }

    /// `view.timeline.snapshot` 的应答：比已应用的旧或不是这个视图的不要，否则整体替换。
    pub fn replace(&mut self, response: &ViewOpenResponse) -> Result<TimelineApply> {
        let snapshot = timeline_snapshot(response)?;
        if response.view_id != self.view_id || response.revision < self.revision {
            return Ok(TimelineApply::Stale);
        }
        let newest = self.newest.max(response.revision);
        *self = Self::from_snapshot(response.view_id.clone(), response.revision, snapshot);
        self.newest = newest;
        Ok(TimelineApply::Applied)
    }

    /// 翻页 op 的应答：这一页在 `page.revision` 里，宿主追到这个版本才算翻完。
    pub fn paged(&mut self, page: &TimelineViewPageResponse) {
        if page.view_id == self.view_id {
            self.newest = self.newest.max(page.revision);
        }
    }

    /// 窗口层的应用规则（不看 viewId）：版本号不连续时不应用；删 `remove`；原位替换
    /// `upsert`；`prepend` 放最前、`append` 放最后；`reorder` 非空时按它重排；最后更新三个
    /// 状态字段与 `conversation`。`kind = snapshot` 时整体替换。
    pub fn apply(&mut self, update: &ViewUpdate) -> TimelineApply {
        if update.revision <= self.revision {
            return TimelineApply::Stale;
        }
        self.newest = self.newest.max(update.revision);
        if update.revision != self.revision + 1 {
            return TimelineApply::SnapshotRequired;
        }
        match (&update.kind, &update.snapshot, &update.delta) {
            (ViewUpdateKind::Snapshot, Some(ViewSnapshot::Timeline(snapshot)), _) => {
                let (view_id, newest) = (std::mem::take(&mut self.view_id), self.newest);
                let freshness = self.freshness;
                *self = Self::from_snapshot(view_id, update.revision, snapshot);
                self.freshness = self.freshness.or(freshness);
                self.newest = newest;
                return TimelineApply::Applied;
            }
            (
                ViewUpdateKind::Delta,
                _,
                Some(ViewDelta::Timeline {
                    prepend,
                    append,
                    upsert,
                    remove,
                    reorder,
                    has_older,
                    has_newer,
                    attached_to_latest,
                    conversation,
                }),
            ) => {
                if !remove.is_empty() || !upsert.is_empty() {
                    let removed = remove.iter().map(String::as_str).collect::<HashSet<_>>();
                    let mut updates = upsert
                        .iter()
                        .map(|message| (message.row_key(), message))
                        .collect::<HashMap<_, _>>();
                    self.rows.retain_mut(|row| {
                        let key = row.row_key();
                        if removed.contains(key.as_str()) {
                            return false;
                        }
                        if let Some(fresh) = updates.remove(&key) {
                            *row = fresh.clone();
                        }
                        true
                    });
                }
                if !prepend.is_empty() {
                    let mut rows =
                        Vec::with_capacity(prepend.len() + self.rows.len() + append.len());
                    rows.extend(prepend.iter().cloned());
                    rows.append(&mut self.rows);
                    self.rows = rows;
                }
                self.rows.extend(append.iter().cloned());
                if let Some(order) = reorder {
                    let mut by_key = self
                        .rows
                        .drain(..)
                        .map(|row| (row.row_key(), row))
                        .collect::<HashMap<_, _>>();
                    self.rows
                        .extend(order.iter().filter_map(|key| by_key.remove(key)));
                }
                self.has_older = *has_older;
                self.has_newer = *has_newer;
                self.attached_to_latest = *attached_to_latest;
                if conversation.is_some() {
                    self.conversation = conversation.clone();
                }
            }
            _ => return TimelineApply::SnapshotRequired,
        }
        self.revision = update.revision;
        TimelineApply::Applied
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/queries/timeline_view_state_tests.rs"]
mod tests;
