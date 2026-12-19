use super::*;

#[test]
fn persisted_preview_keeps_short_keys_nested_payloads_and_defaults() {
    const STORED: &str = r#"{"k":"im.preview.image","a":{"d":"caption","first":{"k":"im.preview.sticker"},"m":true,"n":2,"p":{"count":2},"t":"text"}}"#;
    let preview: PreviewStoragePayload = serde_json::from_str(STORED).unwrap();
    assert_eq!(preview.a.description.as_deref(), Some("caption"));
    assert!(preview.a.first.as_ref().unwrap().a.is_empty());
    assert!(matches!(
        preview.a.name_or_count,
        Some(PreviewNameOrCount::Count(2))
    ));
    assert_eq!(serde_json::to_string(&preview).unwrap(), STORED);
}

#[test]
fn projection_receipt_reads_existing_rows_without_summary_credits() {
    let legacy_without_summary: MessageProjectionReceipt =
        serde_json::from_str(r#"{"ranges":[{"from":4,"to":7}],"materializedSeq":7}"#).unwrap();
    assert_eq!(legacy_without_summary.summary_max_seq, 0);
    assert_eq!(legacy_without_summary.summary_unread_credit, 0);
    assert_eq!(legacy_without_summary.summary_mention_credit, 0);
    assert_eq!(
        serde_json::to_string(&legacy_without_summary).unwrap(),
        r#"{"ranges":[{"from":4,"to":7}],"materializedSeq":7,"summaryMaxSeq":0,"summaryUnreadCredit":0,"summaryMentionCredit":0}"#
    );

    let legacy_with_summary_seq: MessageProjectionReceipt = serde_json::from_str(
        r#"{"ranges":[{"from":4,"to":7}],"materializedSeq":7,"summarySeq":5}"#,
    )
    .unwrap();
    assert_eq!(legacy_with_summary_seq.summary_max_seq, 0);
    assert_eq!(legacy_with_summary_seq.summary_unread_credit, 0);
    assert_eq!(legacy_with_summary_seq.summary_mention_credit, 0);

    let with_credits = MessageProjectionReceipt {
        ranges: vec![SeqRange::new(4, 7).unwrap()],
        materialized_seq: 7,
        summary_max_seq: 14,
        summary_unread_credit: 2,
        summary_mention_credit: 1,
    };
    let encoded = serde_json::to_string(&with_credits).unwrap();
    assert_eq!(
        encoded,
        r#"{"ranges":[{"from":4,"to":7}],"materializedSeq":7,"summaryMaxSeq":14,"summaryUnreadCredit":2,"summaryMentionCredit":1}"#
    );
    let decoded: MessageProjectionReceipt = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.summary_max_seq, 14);
    assert_eq!(decoded.summary_unread_credit, 2);
    assert_eq!(decoded.summary_mention_credit, 1);
}
