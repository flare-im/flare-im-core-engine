use super::ReadPosition;

#[test]
fn normalize_heals_unread_without_last_read() {
    let pos = ReadPosition::from_parts(100, 0, 3).normalize_local();
    assert_eq!(pos.last_read_seq, 97);
}

#[test]
fn merge_prefers_local_unread_when_max_unchanged() {
    let local = ReadPosition::from_parts(100, 99, 1);
    let incoming = ReadPosition::from_parts(100, 99, 34);
    let merged = ReadPosition::merge_with_incoming_summary(local, incoming);
    assert_eq!(merged.last_read_seq, 99);
    assert_eq!(merged.unread_count, 1);
}

#[test]
fn merge_does_not_promote_zero_unread_summary_to_read_tail() {
    let local = ReadPosition::from_parts(0, 0, 0);
    let incoming = ReadPosition::from_parts(100, 0, 0);
    let merged = ReadPosition::merge_with_incoming_summary(local, incoming);
    assert_eq!(merged.max_seq, 100);
    assert_eq!(merged.last_read_seq, 0);
    assert_eq!(merged.unread_count, 0);
}

#[test]
fn skip_recompute_when_local_established() {
    let local = ReadPosition::from_parts(100, 100, 0);
    assert!(local.skip_recompute_after_summary_sync(100));
}

#[test]
fn message_recompute_when_seq_advances_max() {
    let local = ReadPosition::from_parts(150, 149, 1);
    assert!(local.should_recompute_unread_after_message(151, true));
}

#[test]
fn message_skip_replay_when_read_not_established() {
    let local = ReadPosition::from_parts(100, 0, 0);
    assert!(!local.should_recompute_unread_after_message(100, true));
}

#[test]
fn ack_read_seq_does_not_infer_a_prefix_from_sparse_unread() {
    assert_eq!(ReadPosition::from_parts(2, 0, 1).ack_read_seq(), None);
    assert_eq!(ReadPosition::from_parts(10, 3, 1).ack_read_seq(), Some(3));
}

#[test]
fn ack_read_seq_promotes_max_when_fully_read() {
    let pos = ReadPosition::from_parts(100, 80, 0);
    assert_eq!(pos.ack_read_seq(), Some(100));
}
