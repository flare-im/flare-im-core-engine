use super::*;

#[test]
fn corrupt_receipts_fail_instead_of_treating_projected_messages_as_new() {
    for value in [
        "bad json",
        r#"{"ranges":[{"from":0,"to":3}],"materializedSeq":3}"#,
        r#"{"ranges":[{"from":9,"to":3}],"materializedSeq":9}"#,
    ] {
        let mut conversation = Conversation::default();
        conversation
            .ext
            .insert(EXT_MESSAGE_PROJECTION.into(), value.into());
        assert!(message_projection_coverage(&conversation).is_err());
    }
}

#[test]
fn remote_receipts_are_discarded_and_local_receipts_keep_their_gaps() {
    let mut local = Conversation::default();
    local.ext.insert(
        EXT_MESSAGE_PROJECTION.into(),
        r#"{"ranges":[{"from":1,"to":3},{"from":5,"to":5}],"materializedSeq":5}"#.into(),
    );
    let mut remote = Conversation::default();
    remote.ext.insert(
        EXT_MESSAGE_PROJECTION.into(),
        r#"[{"from":1,"to":999}]"#.into(),
    );
    preserve_message_projection(Some(&local), &mut remote);
    let coverage = message_projection_coverage(&remote).unwrap();
    assert!(coverage.range_containing(3).is_some());
    assert!(coverage.range_containing(4).is_none());
    preserve_message_projection(None, &mut remote);
    assert!(!remote.ext.contains_key(EXT_MESSAGE_PROJECTION));
}
#[test]
fn a_same_watermark_summary_keeps_projected_mentions_until_the_read_position_moves() {
    let local = Conversation {
        max_seq: 5,
        unread_count: 1,
        mention_count: 1,
        mention_me: true,
        ..Default::default()
    };
    let mut remote = Conversation {
        max_seq: 5,
        ..Default::default()
    };
    let merged = crate::domain::merge_incoming_conversation_summary(Some(&local), &remote);
    assert_eq!(
        (merged.unread_count, merged.mention_count, merged.mention_me),
        (1, 1, true)
    );
    remote.last_read_seq = 5;
    let read = crate::domain::merge_incoming_conversation_summary(Some(&local), &remote);
    assert_eq!(
        (read.unread_count, read.mention_count, read.mention_me),
        (0, 0, false)
    );
}

#[test]
fn summaries_preserve_projection_holes_without_inventing_a_read_position() {
    let mut local = Conversation {
        max_seq: 2,
        unread_count: 1,
        ..Default::default()
    };
    local.ext.insert(
        EXT_MESSAGE_PROJECTION.into(),
        r#"{"ranges":[{"from":2,"to":2}],"materializedSeq":2,"summarySeq":0}"#.into(),
    );
    let stale = Conversation {
        max_seq: 2,
        unread_count: 1,
        ..Default::default()
    };
    let merged = crate::domain::merge_incoming_conversation_summary(Some(&local), &stale);
    assert_eq!(merged.last_read_seq, 0);
    assert_eq!(message_projection_receipt(&merged).unwrap().summary_seq, 0);
    assert!(
        message_projection_coverage(&merged)
            .unwrap()
            .range_containing(1)
            .is_none()
    );

    let fresh = Conversation {
        max_seq: 3,
        unread_count: 3,
        ..Default::default()
    };
    let merged = crate::domain::merge_incoming_conversation_summary(Some(&local), &fresh);
    assert_eq!(message_projection_receipt(&merged).unwrap().summary_seq, 3);
    assert!(
        message_projection_coverage(&merged)
            .unwrap()
            .range_containing(1)
            .is_none(),
        "a count summary cannot prove that a message projection committed"
    );
}
