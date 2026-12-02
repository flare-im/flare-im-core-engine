//! 已证实连续区间。
//!
//! 每个会话一组互不重叠、互不相邻的闭区间 `[from, to]`（seq）。区间内每个 seq 要么本地有
//! 对应的消息行，要么已被服务端证明没有可见消息（非消息事件、tombstone、不可见历史）。
//! 往旧翻页只在区间内读本地，碰到区间边界才向服务端要；有没有更早的消息也只由区间回答，
//! 不再按「本地页装满没有」或「最旧一条是不是 seq 1」去猜。
//!
//! 区间只从服务端的证明写入：连续同步页、游标推进、冷启动尾页与快照行、回填页、本地清空记录。
//! 单条实时推送不写；本地删除、撤回、过期也不改区间（被删的消息是有意不显示的，那里仍然完整）。
//! 宁可漏标：漏标的代价是多一次回填，误标会藏住缺口。

use serde::{Deserialize, Serialize};

/// 闭区间 `[from, to]`，`1 <= from <= to`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SeqRange {
    pub from: u64,
    pub to: u64,
}

impl SeqRange {
    /// seq 从 1 起，`from = 0` 按 1 处理；空区间返回 `None`。
    pub fn new(from: u64, to: u64) -> Option<Self> {
        let from = from.max(1);
        (to >= from).then_some(Self { from, to })
    }

    pub fn contains(&self, seq: u64) -> bool {
        self.from <= seq && seq <= self.to
    }
}

/// 一个会话的全部已证实区间：按 `from` 升序、互不重叠、互不相邻。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimelineCoverage {
    ranges: Vec<SeqRange>,
}

impl TimelineCoverage {
    pub fn new() -> Self {
        Self::default()
    }

    /// 任意顺序、可重叠的区间合并成规范形式（存储层读出的行不保证已合并）。
    pub fn from_ranges(ranges: impl IntoIterator<Item = SeqRange>) -> Self {
        let mut ranges: Vec<_> = ranges.into_iter().collect();
        ranges.sort_unstable();
        ranges.dedup_by(|next, current| {
            if next.from > current.to.saturating_add(1) {
                return false;
            }
            current.to = current.to.max(next.to);
            true
        });
        Self { ranges }
    }

    pub fn ranges(&self) -> &[SeqRange] {
        &self.ranges
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// 并入一段，与相邻、重叠的区间合并；返回区间是否因此变化。
    pub fn insert(&mut self, range: SeqRange) -> bool {
        let start = self
            .ranges
            .partition_point(|existing| existing.to.saturating_add(1) < range.from);
        let end = start
            + self.ranges[start..]
                .partition_point(|existing| existing.from <= range.to.saturating_add(1));
        if start == end {
            self.ranges.insert(start, range);
            return true;
        }
        let first = self.ranges[start];
        let merged = SeqRange {
            from: first.from.min(range.from),
            to: self.ranges[end - 1].to.max(range.to),
        };
        if first == merged {
            return false;
        }
        self.ranges[start] = merged;
        self.ranges.drain(start + 1..end);
        true
    }

    pub fn range_containing(&self, seq: u64) -> Option<SeqRange> {
        let at = self.ranges.partition_point(|range| range.to < seq);
        self.ranges
            .get(at)
            .filter(|range| range.contains(seq))
            .copied()
    }

    /// 最高已证实 seq；没有区间时为 0。比它新的本地行是「头部未证实行」。
    pub fn highest_proven_seq(&self) -> u64 {
        self.ranges.last().map(|range| range.to).unwrap_or(0)
    }

    /// 最高已证实 seq 所在的那一段，即接着最新消息的那一段。
    pub fn latest_range(&self) -> Option<SeqRange> {
        self.ranges.last().copied()
    }

    /// `[1, seq]` 是否全部已证实；`seq = 0` 恒为真。
    pub fn proven_from_start(&self, seq: u64) -> bool {
        seq == 0
            || self
                .ranges
                .first()
                .is_some_and(|range| range.from == 1 && range.to >= seq)
    }

    /// 并入可见下限 `[1, floor]`：本地清空记录与服务端的历史可见起点之下没有可见消息。
    pub fn with_visibility_floor(mut self, floor: u64) -> Self {
        if let Some(range) = cleared_history_range(floor) {
            self.insert(range);
        }
        self
    }

    /// 窗口最旧一行（seq 为 `oldest_seq`）之下还有没有可见消息：本地在它之下还有行，
    /// 或者 `[1, oldest_seq - 1]` 没有全部证实，都算还有。空窗口传会话 `max_seq + 1`。
    pub fn has_older(&self, oldest_seq: u64, local_rows_below: bool) -> bool {
        local_rows_below || !self.proven_from_start(oldest_seq.saturating_sub(1))
    }
}

/// Extend a proven cursor with committed sequences sorted in ascending order. Repeated sequences
/// and zero do not advance the cursor.
pub(crate) fn contiguous_message_seq(known_seq: u64, sorted_seqs: &[u64]) -> u64 {
    let first_new = sorted_seqs.partition_point(|seq| *seq <= known_seq);
    let mut contiguous = known_seq;
    for &seq in &sorted_seqs[first_new..] {
        if seq > contiguous.saturating_add(1) {
            break;
        }
        contiguous = seq;
    }
    contiguous
}

/// 连续同步页：`after_seq` 之后逐个 seq 给出了消息、事件或 tombstone，连续到 `contiguous_to`。
/// 证明 `[after_seq + 1, contiguous_to]`；`after_seq = 0` 时从 1 起。
pub fn contiguous_page_range(after_seq: u64, contiguous_to: u64) -> Option<SeqRange> {
    SeqRange::new(after_seq.saturating_add(1), contiguous_to)
}

/// 同步游标从 `from` 推进到 `to`：推进前已逐个 seq 证明本地有行或服务端证明那里没有消息。
pub fn cursor_advance_range(from: u64, to: u64) -> Option<SeqRange> {
    SeqRange::new(from.saturating_add(1), to)
}

/// 冷启动尾页：服务端只回最新一段与水位 `max_seq`，证明从页内最小 seq 到水位；**不**从 1 起。
pub fn tail_page_range(min_item_seq: u64, max_seq: u64) -> Option<SeqRange> {
    if min_item_seq == 0 {
        return None;
    }
    SeqRange::new(min_item_seq, max_seq)
}

/// 快照行（冷启 bundle、gap-too-large 重建）：会话最新的若干条消息，由新到旧连着取出，
/// 证明它们的最小到最大 seq 之间没有别的消息。只到行内最大 seq，不延到水位。
pub fn snapshot_rows_range(seqs: impl IntoIterator<Item = u64>) -> Option<SeqRange> {
    let (mut min, mut max) = (u64::MAX, 0);
    for seq in seqs.into_iter().filter(|seq| *seq > 0) {
        min = min.min(seq);
        max = max.max(seq);
    }
    SeqRange::new(min, max)
}

/// 回填页（`before = before_seq`）：服务端取 `before_seq` 之前最新的一页可见消息，多取一条判断
/// `has_more`。
/// - 还有更早：页内最小 seq `m` 到 `before_seq - 1` 之间没有别的可见消息，证明 `[m, before_seq - 1]`；
/// - 没有更早：`before_seq` 之前的可见消息就是这一页（可以为空），证明 `[1, before_seq - 1]`。
///   新成员的历史可见下限由服务端执行，回填到下限时同样回 `has_more = false`，客户端不必知道下限。
pub fn backfill_page_range(
    before_seq: u64,
    item_seqs: impl IntoIterator<Item = u64>,
    has_more: bool,
) -> Option<SeqRange> {
    let to = before_seq.checked_sub(1)?;
    if !has_more {
        return SeqRange::new(1, to);
    }
    let min = item_seqs
        .into_iter()
        .filter(|seq| *seq > 0 && *seq < before_seq)
        .min()?;
    SeqRange::new(min, to)
}

/// 本地清空记录（可见下限 `floor`）：下限及以下没有可见消息，证明 `[1, floor]`。
pub fn cleared_history_range(floor: u64) -> Option<SeqRange> {
    SeqRange::new(1, floor)
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/timeline/policy/tests.rs"]
mod tests;
