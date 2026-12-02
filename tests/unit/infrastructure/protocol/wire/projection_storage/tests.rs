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
fn projection_receipt_reads_existing_rows_without_summary_sequence() {
    let receipt: MessageProjectionReceipt =
        serde_json::from_str(r#"{"ranges":[{"from":4,"to":7}],"materializedSeq":7}"#).unwrap();
    assert_eq!(receipt.summary_seq, 0);
    assert_eq!(
        serde_json::to_string(&receipt).unwrap(),
        r#"{"ranges":[{"from":4,"to":7}],"materializedSeq":7,"summarySeq":0}"#
    );
}
