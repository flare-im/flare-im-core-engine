use flare_im_core_protocol_grpc_types::common::Message as ProtoMessage;

use super::*;

fn row(key: &str, seq: u64) -> IMMessage {
    IMMessage::try_from(ProtoMessage {
        conversation_id: "c1".into(),
        client_msg_id: key.into(),
        server_id: format!("s-{key}"),
        conversation_seq: seq,
        ..Default::default()
    })
    .unwrap()
}

fn window(rows: Vec<IMMessage>) -> TimelineWindow {
    TimelineWindow {
        conversation_id: "c1".into(),
        conversation: None,
        messages: rows,
        has_older: true,
        attached_to_latest: true,
        anchor_key: None,
    }
}

fn delta(change: TimelineChange) -> ViewDelta {
    match change {
        TimelineChange::Delta(delta) => *delta,
        other => panic!("expected a delta, got {other:?}"),
    }
}

fn keys(rows: &[IMMessage]) -> Vec<String> {
    rows.iter().map(IMMessage::row_key).collect()
}

#[test]
fn confirmed_row_keys_do_not_alias_and_ack_migrates_only_its_local_row() {
    let mut first = IMMessage::try_from(ProtoMessage {
        server_id: "s1".into(),
        client_msg_id: "shared".into(),
        conversation_id: "c".into(),
        sender_id: "alice".into(),
        conversation_seq: 1,
        ..Default::default()
    })
    .unwrap();
    let mut second = first.clone();
    second.server_id = "s2".into();
    second.sender_id = "bob".into();
    second.conversation_seq = 2;
    let mut window = TimelineWindow {
        conversation_id: "c".into(),
        conversation: None,
        messages: vec![first.clone()],
        has_older: false,
        attached_to_latest: true,
        anchor_key: None,
    };
    assert!(merge_live(&mut window, &[second.clone()]));
    assert_eq!(window.messages.len(), 2);
    first.server_id = "shared".into();
    first.conversation_seq = 0;
    first.local_state.is_local = true;
    let local_key = first.row_key();
    window.messages = vec![first.clone(), second];
    let mut ack = first.clone();
    ack.server_id = "s3".into();
    ack.conversation_seq = 3;
    ack.local_state.is_local = false;
    apply_reread_rows(&mut window, &HashSet::from([local_key]), &[ack], 0);
    assert_eq!(window.messages.len(), 2);
    assert_eq!(window.messages[0].server_id, "s2");
    assert_eq!(window.messages[1].server_id, "s3");
}

#[test]
fn acknowledgement_reread_does_not_reintroduce_hidden_history() {
    let mut pending = row("pending", 0);
    pending.sender_id = "alice".into();
    pending.local_state.is_local = true;
    let pending_key = pending.row_key();
    let mut confirmed = pending.clone();
    confirmed.conversation_seq = 5;
    confirmed.local_state.is_local = false;

    let mut timeline = window(vec![pending]);
    apply_reread_rows(
        &mut timeline,
        &HashSet::from([pending_key]),
        &[confirmed],
        5,
    );

    assert!(timeline.messages.is_empty());
}

#[test]
fn live_confirmation_matches_a_pending_row_by_sender_and_client_id() {
    let mut pending = row("shared", 0);
    pending.sender_id = "alice".into();
    pending.local_state.is_local = true;
    let mut foreign = pending.clone();
    foreign.server_id = "foreign".into();
    foreign.sender_id = "bob".into();
    foreign.conversation_seq = 1;
    foreign.local_state.is_local = false;
    let mut confirmed = pending.clone();
    confirmed.conversation_seq = 2;
    confirmed.local_state.is_local = false;

    let mut timeline = window(Vec::new());
    assert!(merge_live(&mut timeline, &[pending, foreign, confirmed]));
    assert_eq!(
        keys(&timeline.messages),
        ["server:foreign", "server:s-shared"]
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "run from the performance baseline gate"]
fn benchmark_timeline_merge() {
    use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, black_box};

    let mut criterion = Criterion::default().without_plots();
    let mut group = criterion.benchmark_group("timeline_merge");
    for count in [100, 1_000] {
        let existing = window((1..=count).map(|seq| row(&seq.to_string(), seq)).collect());
        let incoming = (count + 1..=count * 2)
            .map(|seq| row(&seq.to_string(), seq))
            .collect::<Vec<_>>();
        group.throughput(Throughput::Elements(count));
        group.bench_function(BenchmarkId::new("append_batch", count), |bencher| {
            bencher.iter_batched_ref(
                || existing.clone(),
                |timeline| black_box(merge_live(timeline, black_box(&incoming))),
                BatchSize::LargeInput,
            );
        });
    }
    group.finish();
    criterion.final_summary();
}

#[test]
fn rows_added_at_both_ends_are_prepend_and_append() {
    let old = window(vec![row("b", 2), row("c", 3)]);
    let new = window(vec![row("a", 1), row("b", 2), row("c", 3), row("d", 4)]);
    let ViewDelta::Timeline {
        prepend,
        append,
        upsert,
        remove,
        reorder,
        ..
    } = delta(timeline_change(&old, &new, CompareRows::None))
    else {
        panic!("timeline delta");
    };
    assert_eq!(keys(&prepend), vec!["server:s-a"]);
    assert_eq!(keys(&append), vec!["server:s-d"]);
    assert!(upsert.is_empty() && remove.is_empty() && reorder.is_none());
}

#[test]
fn a_row_added_in_the_middle_comes_with_a_reorder() {
    let old = window(vec![row("a", 1), row("c", 3)]);
    let new = window(vec![row("a", 1), row("b", 2), row("c", 3)]);
    let ViewDelta::Timeline {
        append, reorder, ..
    } = delta(timeline_change(&old, &new, CompareRows::None))
    else {
        panic!("timeline delta");
    };
    assert_eq!(keys(&append), vec!["server:s-b"]);
    assert_eq!(
        reorder,
        Some(vec![
            "server:s-a".into(),
            "server:s-b".into(),
            "server:s-c".into()
        ])
    );
}

#[test]
fn a_changed_row_is_an_upsert_only_when_compared() {
    let old = window(vec![row("a", 1)]);
    let mut edited = row("a", 1);
    edited.is_edited = true;
    let new = window(vec![edited]);
    assert!(matches!(
        timeline_change(&old, &new, CompareRows::None),
        TimelineChange::None
    ));
    let ViewDelta::Timeline { upsert, .. } = delta(timeline_change(&old, &new, CompareRows::All))
    else {
        panic!("timeline delta");
    };
    assert_eq!(keys(&upsert), vec!["server:s-a"]);
}

#[test]
fn replacing_every_row_is_a_snapshot_and_duplicate_keys_too() {
    let old = window(vec![row("a", 1)]);
    let new = window(vec![row("b", 2)]);
    assert!(matches!(
        timeline_change(&old, &new, CompareRows::None),
        TimelineChange::Snapshot
    ));
    let duplicated = window(vec![row("a", 1), row("a", 2)]);
    assert!(matches!(
        timeline_change(&old, &duplicated, CompareRows::None),
        TimelineChange::Snapshot
    ));
}

#[test]
fn a_detached_window_takes_no_new_rows_from_live_messages() {
    let mut detached = window(vec![row("a", 1)]);
    detached.attached_to_latest = false;
    assert!(!merge_live(&mut detached, &[row("b", 2)]));
    assert_eq!(keys(&detached.messages), vec!["server:s-a"]);

    let mut attached = window(vec![row("a", 5)]);
    assert!(merge_live(&mut attached, &[row("old", 1), row("b", 6)]));
    assert_eq!(keys(&attached.messages), vec!["server:s-a", "server:s-b"]);
}

#[test]
fn trimming_the_newer_end_detaches_the_window() {
    let mut full = window(vec![row("a", 1), row("b", 2), row("c", 3)]);
    full.trim_newer_end(2);
    assert_eq!(keys(&full.messages), vec!["server:s-a", "server:s-b"]);
    assert!(!full.attached_to_latest);
    let mut tail = window(vec![row("a", 1), row("b", 2), row("c", 3)]);
    tail.has_older = false;
    tail.trim_older_end(2);
    assert_eq!(keys(&tail.messages), vec!["server:s-b", "server:s-c"]);
    assert!(tail.has_older);
}
