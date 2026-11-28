use super::decode_single_conversation_items;
use crate::domain::sync::{SyncPage, SyncPageEntry, SyncPageItem};

#[test]
fn typed_skip_item_advances_seq_without_message() {
    let decoded = decode_single_conversation_items(
        &SyncPage {
            conversation_id: "conv-1".to_string(),
            entries: vec![SyncPageEntry {
                conversation_seq: 42,
                item: SyncPageItem::Absent,
            }],
            max_conversation_seq: 42,
            ..Default::default()
        },
        41,
    );

    assert!(decoded.has_decoded_items);
    assert_eq!(decoded.covered_item_seqs, vec![42]);
    assert!(decoded.messages.is_empty());
    assert!(decoded.events.is_empty());
}

#[test]
fn unspecified_item_is_not_guessed_from_payload() {
    let decoded = decode_single_conversation_items(
        &SyncPage {
            conversation_id: "conv-1".to_string(),
            entries: vec![SyncPageEntry {
                conversation_seq: 43,
                item: SyncPageItem::Missing,
            }],
            max_conversation_seq: 43,
            ..Default::default()
        },
        42,
    );

    assert!(!decoded.has_decoded_items);
    assert!(decoded.covered_item_seqs.is_empty());
    assert!(decoded.messages.is_empty());
    assert!(decoded.events.is_empty());
}
