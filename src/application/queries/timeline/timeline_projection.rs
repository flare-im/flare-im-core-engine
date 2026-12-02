//! State transitions for one registered timeline window.

use crate::domain::{
    IMMessage, TimelineAnchor, TimelineFreshness, TimelineViewSnapshot, ViewSnapshot, ViewUpdate,
    ViewUpdateKind,
};

use super::timeline_window::{
    CompareRows, MAX_TIMELINE_WINDOW_MESSAGES, TimelineChange, TimelineWindow, append_newer,
    prepend_older, timeline_change,
};

pub(crate) struct TimelineViewRegistration {
    /// 页大小（打开时的 `messageLimit`，往旧往新翻页没给时也用它）。
    pub(crate) page_size: u32,
    pub(crate) order: u64,
    pub(crate) revision: u64,
    pub(crate) freshness: TimelineFreshness,
    pub(crate) window: TimelineWindow,
    pub(crate) cached_open: bool,
    pub(crate) pending_anchor: Option<PendingTimelineAnchor>,
}

pub(crate) struct PendingTimelineAnchor {
    pub(crate) anchor: TimelineAnchor,
    pub(crate) seq: u64,
    pub(crate) state: AnchorPullState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnchorPullState {
    Waiting,
    Running,
    RetryAfterCurrent,
}

impl TimelineViewRegistration {
    pub(crate) fn snapshot(&self) -> TimelineViewSnapshot {
        self.window.snapshot(self.freshness)
    }

    pub(crate) fn commit_older_page(
        &mut self,
        view_id: &str,
        oldest_seq: Option<u64>,
        rows: &[IMMessage],
        has_older: bool,
    ) -> (u32, u64, Option<ViewUpdate>) {
        if self.window.oldest_seq() != oldest_seq {
            return (0, self.revision, None);
        }
        let mut next = self.window.clone();
        let loaded = prepend_older(&mut next, rows);
        next.has_older = has_older;
        next.trim_newer_end(MAX_TIMELINE_WINDOW_MESSAGES);
        let update = commit_timeline(view_id, self, next, CompareRows::None);
        (loaded, self.revision, update)
    }

    pub(crate) fn commit_newer_page(
        &mut self,
        view_id: &str,
        newest_seq: u64,
        rows: &[IMMessage],
        latest_head: Option<&[IMMessage]>,
    ) -> (u32, u64, Option<ViewUpdate>) {
        if self.window.attached_to_latest || self.window.newest_seq() != Some(newest_seq) {
            return (0, self.revision, None);
        }
        let mut next = self.window.clone();
        let mut loaded = append_newer(&mut next, rows);
        if let Some(head) = latest_head {
            loaded += append_newer(&mut next, head);
            next.attached_to_latest = true;
        }
        next.trim_older_end(MAX_TIMELINE_WINDOW_MESSAGES);
        let update = commit_timeline(view_id, self, next, CompareRows::None);
        (loaded, self.revision, update)
    }
}

/// 换上新窗口；有变化时版本号加 1 并给出对应的更新。
pub(crate) fn commit_timeline(
    view_id: &str,
    registration: &mut TimelineViewRegistration,
    next: TimelineWindow,
    compare: CompareRows<'_>,
) -> Option<ViewUpdate> {
    commit_timeline_at_checkpoint(view_id, registration, next, compare, None)
}

pub(crate) fn commit_timeline_at_checkpoint(
    view_id: &str,
    registration: &mut TimelineViewRegistration,
    next: TimelineWindow,
    compare: CompareRows<'_>,
    checkpoint: Option<TimelineFreshness>,
) -> Option<ViewUpdate> {
    let freshness = registration.freshness;
    let advanced = checkpoint.filter(|checkpoint| {
        (
            checkpoint.local_version,
            checkpoint.last_synced_at,
            checkpoint.first_sync_complete,
        ) > (
            freshness.local_version,
            freshness.last_synced_at,
            freshness.first_sync_complete,
        )
    });
    let change = if let Some(checkpoint) = advanced {
        registration.freshness = checkpoint;
        TimelineChange::Snapshot
    } else {
        timeline_change(&registration.window, &next, compare)
    };
    if next.attached_to_latest
        || next.oldest_seq() != registration.window.oldest_seq()
        || next.newest_seq() != registration.window.newest_seq()
    {
        registration.cached_open = false;
    }
    registration.window = next;
    match change {
        TimelineChange::None => None,
        TimelineChange::Delta(delta) => {
            registration.revision += 1;
            Some(ViewUpdate {
                view_id: view_id.to_string(),
                revision: registration.revision,
                kind: ViewUpdateKind::Delta,
                snapshot: None,
                delta: Some(*delta),
            })
        }
        TimelineChange::Snapshot => {
            registration.revision += 1;
            Some(timeline_snapshot_update(view_id, registration))
        }
    }
}

/// 整体换成新窗口（回到最新、清空记录），版本号加 1，以快照推出。
pub(crate) fn replace_timeline(
    view_id: &str,
    registration: &mut TimelineViewRegistration,
    next: TimelineWindow,
) -> ViewUpdate {
    registration.window = next;
    registration.cached_open = false;
    registration.pending_anchor = None;
    registration.revision += 1;
    timeline_snapshot_update(view_id, registration)
}

fn timeline_snapshot_update(view_id: &str, registration: &TimelineViewRegistration) -> ViewUpdate {
    let mut snapshot = registration.snapshot();
    snapshot.freshness = registration
        .freshness
        .first_sync_complete
        .then_some(registration.freshness);
    ViewUpdate {
        view_id: view_id.to_string(),
        revision: registration.revision,
        kind: ViewUpdateKind::Snapshot,
        snapshot: Some(ViewSnapshot::Timeline(snapshot)),
        delta: None,
    }
}
