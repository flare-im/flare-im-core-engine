use super::*;

fn range(from: u64, to: u64) -> SeqRange {
    SeqRange::new(from, to).expect("non-empty range")
}

fn pairs(coverage: &TimelineCoverage) -> Vec<(u64, u64)> {
    coverage
        .ranges()
        .iter()
        .map(|range| (range.from, range.to))
        .collect()
}

#[test]
fn empty_and_reversed_ranges_are_rejected_and_zero_starts_at_one() {
    assert_eq!(SeqRange::new(5, 4), None);
    assert_eq!(SeqRange::new(0, 0), None);
    assert_eq!(SeqRange::new(0, 3), Some(range(1, 3)));
}

#[test]
fn insert_merges_overlapping_and_adjacent_ranges() {
    let mut coverage = TimelineCoverage::new();
    assert!(coverage.insert(range(10, 20)));
    assert!(coverage.insert(range(30, 40)));
    assert_eq!(pairs(&coverage), vec![(10, 20), (30, 40)]);

    assert!(coverage.insert(range(21, 25)), "adjacent below is joined");
    assert_eq!(pairs(&coverage), vec![(10, 25), (30, 40)]);

    assert!(coverage.insert(range(26, 29)), "filling the gap joins both");
    assert_eq!(pairs(&coverage), vec![(10, 40)]);

    assert!(
        coverage.insert(range(1, 12)),
        "overlap below extends the start"
    );
    assert_eq!(pairs(&coverage), vec![(1, 40)]);

    assert!(
        !coverage.insert(range(5, 39)),
        "a contained range changes nothing"
    );
    assert_eq!(pairs(&coverage), vec![(1, 40)]);
}

#[test]
fn from_ranges_normalises_unordered_overlapping_rows() {
    let coverage =
        TimelineCoverage::from_ranges([range(50, 60), range(1, 3), range(55, 70), range(4, 4)]);
    assert_eq!(pairs(&coverage), vec![(1, 4), (50, 70)]);
}

#[test]
fn bulk_and_incremental_ranges_agree_for_unsorted_fragments_and_the_upper_boundary() {
    let fragments = (1..=200)
        .rev()
        .flat_map(|seq| {
            [
                range(seq * 10, seq * 10 + 3),
                range(seq * 10 + 4, seq * 10 + 5),
            ]
        })
        .chain([range(u64::MAX, u64::MAX), range(u64::MAX - 3, u64::MAX - 1)])
        .collect::<Vec<_>>();
    let bulk = TimelineCoverage::from_ranges(fragments.iter().copied());
    let mut incremental = TimelineCoverage::new();
    for fragment in fragments {
        incremental.insert(fragment);
    }
    assert_eq!(bulk, incremental);
    assert_eq!(bulk.ranges().len(), 201);
    assert_eq!(bulk.range_containing(15), Some(range(10, 15)));
    assert_eq!(bulk.range_containing(16), None);
    assert_eq!(bulk.latest_range(), Some(range(u64::MAX - 3, u64::MAX)));
}

#[test]
fn contiguous_cursor_handles_duplicates_missing_sequences_and_the_upper_boundary() {
    assert_eq!(contiguous_message_seq(0, &[0, 0, 1, 1, 3]), 1);
    assert_eq!(contiguous_message_seq(42, &[1, 41, 43, 43, 44, 46]), 44);
    assert_eq!(
        contiguous_message_seq(u64::MAX - 1, &[u64::MAX, u64::MAX]),
        u64::MAX
    );
    assert_eq!(contiguous_message_seq(u64::MAX, &[u64::MAX]), u64::MAX);
}

#[test]
fn lookups_answer_from_the_merged_ranges() {
    let coverage = TimelineCoverage::from_ranges([range(1, 36), range(980, 1000)]);
    assert_eq!(coverage.range_containing(36), Some(range(1, 36)));
    assert_eq!(coverage.range_containing(37), None);
    assert_eq!(coverage.range_containing(980), Some(range(980, 1000)));
    assert_eq!(coverage.range_containing(1001), None);
    assert_eq!(coverage.highest_proven_seq(), 1000);
    assert_eq!(coverage.latest_range(), Some(range(980, 1000)));
    assert!(coverage.proven_from_start(36));
    assert!(!coverage.proven_from_start(37));
    assert!(coverage.proven_from_start(0));
    assert!(!TimelineCoverage::new().proven_from_start(1));
}

#[test]
fn has_older_is_decided_by_the_ranges_and_the_rows_below() {
    let coverage = TimelineCoverage::from_ranges([range(1, 12)]);
    assert!(
        !coverage.has_older(3, false),
        "1 and 2 are proven to hold no message"
    );
    assert!(
        coverage.has_older(3, true),
        "rows below the window are older messages"
    );
    let tail = TimelineCoverage::from_ranges([range(980, 1000)]);
    assert!(
        tail.has_older(980, false),
        "a tail range does not reach the start"
    );
    assert!(
        !TimelineCoverage::new().has_older(1, false),
        "nothing is below seq 1"
    );
    assert!(TimelineCoverage::new().has_older(2, false));
}

#[test]
fn the_visibility_floor_is_proven_from_the_start() {
    let coverage = TimelineCoverage::from_ranges([range(11, 14)]).with_visibility_floor(10);
    assert_eq!(pairs(&coverage), vec![(1, 14)]);
    assert!(!coverage.has_older(11, false));
    assert_eq!(
        pairs(&TimelineCoverage::new().with_visibility_floor(0)),
        vec![]
    );
}

#[test]
fn a_contiguous_page_proves_from_after_plus_one() {
    assert_eq!(contiguous_page_range(0, 12), Some(range(1, 12)));
    assert_eq!(contiguous_page_range(40, 52), Some(range(41, 52)));
    assert_eq!(
        contiguous_page_range(40, 40),
        None,
        "no progress proves nothing"
    );
    assert_eq!(cursor_advance_range(990, 1000), Some(range(991, 1000)));
    assert_eq!(cursor_advance_range(990, 990), None);
}

#[test]
fn a_cold_start_tail_does_not_start_at_one() {
    assert_eq!(tail_page_range(980, 1000), Some(range(980, 1000)));
    assert_eq!(tail_page_range(0, 1000), None);
    assert_eq!(
        snapshot_rows_range([1000, 980, 0, 990]),
        Some(range(980, 1000))
    );
    assert_eq!(snapshot_rows_range([]), None);
}

#[test]
fn a_backfill_page_proves_down_to_its_oldest_row_or_to_the_start() {
    assert_eq!(
        backfill_page_range(980, [940, 979, 960], true),
        Some(range(940, 979))
    );
    assert_eq!(
        backfill_page_range(5, [3, 4], false),
        Some(range(1, 4)),
        "no more history: the start is reached"
    );
    assert_eq!(
        backfill_page_range(5000, [], false),
        Some(range(1, 4999)),
        "an empty last page proves everything below"
    );
    assert_eq!(backfill_page_range(5000, [], true), None);
    assert_eq!(
        backfill_page_range(10, [12, 7], true),
        Some(range(7, 9)),
        "rows at or above the anchor are ignored"
    );
    assert_eq!(backfill_page_range(1, [], false), None);
    assert_eq!(cleared_history_range(10), Some(range(1, 10)));
    assert_eq!(cleared_history_range(0), None);
}
