use super::*;

#[tokio::test]
async fn only_recorded_sequences_are_covered() {
    let registry = AppliedEventSeqs::new();
    registry.record("c1", 5).await;
    assert!(registry.contains("c1", 5).await);
    assert!(!registry.contains("c1", 6).await);
}

#[tokio::test]
async fn per_conversation_capacity_evicts_lowest_seq() {
    let registry = AppliedEventSeqs::new();
    for seq in 1..=(MAX_SEQS_PER_CONVERSATION as u64 + 8) {
        registry.record("c1", seq).await;
    }
    // 最小（最老）的 seq 被淘汰，最新的保留
    assert!(!registry.contains("c1", 1).await);
    assert!(
        registry
            .contains("c1", MAX_SEQS_PER_CONVERSATION as u64 + 8)
            .await
    );
}

#[tokio::test]
async fn seqs_in_range_is_exclusive_inclusive() {
    let registry = AppliedEventSeqs::new();
    for seq in [3_u64, 4, 6, 9] {
        registry.record("c1", seq).await;
    }
    assert_eq!(registry.seqs_in_range("c1", 3, 6).await, vec![4, 6]);
    assert!(registry.seqs_in_range("c1", 6, 3).await.is_empty());
    assert!(registry.seqs_in_range("c1", 6, 6).await.is_empty());
    assert_eq!(
        registry.seqs_in_range("c1", 0, u64::MAX).await,
        vec![3, 4, 6, 9]
    );
    assert!(
        registry
            .seqs_in_range("missing", 0, u64::MAX)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn zero_seq_and_empty_conversation_are_ignored() {
    let registry = AppliedEventSeqs::new();
    registry.record("c1", 0).await;
    registry.record("  ", 7).await;
    assert!(registry.seqs_in_range("c1", 0, u64::MAX).await.is_empty());
}
