use super::{MediaWarmupCandidate, MediaWarmupPlan};
use crate::application::commands::sync_engine::{AttentionState, ConvergencePriority};
use crate::domain::MediaProgressiveStage;

fn candidate(conversation_id: &str, file_id: &str, message_seq: u64) -> MediaWarmupCandidate {
    MediaWarmupCandidate::new(
        conversation_id,
        file_id,
        message_seq,
        MediaProgressiveStage::Thumbnail,
        16_384,
    )
}

#[test]
fn media_warmup_orders_by_attention_then_recent_message() {
    let mut attention = AttentionState::default();
    attention.open_timeline("fg");
    attention.set_visible(["visible"]);
    attention.mark_recent("recent");

    let plan = MediaWarmupPlan::from_candidates(
        &attention,
        vec![
            candidate("cold", "file-cold", 99),
            candidate("visible", "file-visible-old", 1),
            candidate("recent", "file-recent", 100),
            candidate("fg", "file-fg-old", 2),
            candidate("fg", "file-fg-new", 3),
        ],
        5,
    );

    let ids: Vec<_> = plan
        .items
        .iter()
        .map(|item| item.file_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![
            "file-fg-new",
            "file-fg-old",
            "file-visible-old",
            "file-recent",
            "file-cold"
        ]
    );
    assert_eq!(plan.items[0].priority, ConvergencePriority::P0Foreground);
}

#[test]
fn media_warmup_is_bounded_and_content_deduped() {
    let mut attention = AttentionState::default();
    attention.open_timeline("fg");

    let plan = MediaWarmupPlan::from_candidates(
        &attention,
        vec![
            candidate("fg", "same-content", 1),
            candidate("fg", "same-content", 10),
            candidate("fg", "other-content", 9),
            candidate("cold", "cold-content", 100),
        ],
        2,
    );

    let ids: Vec<_> = plan
        .items
        .iter()
        .map(|item| item.file_id.as_str())
        .collect();
    assert_eq!(ids, vec!["same-content", "other-content"]);
    assert_eq!(plan.items[0].message_seq, 10);
}
