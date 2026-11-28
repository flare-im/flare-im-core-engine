use super::{
    DEFAULT_SYNC_CONCURRENCY, MAX_MULTI_CONVERSATION_BATCH_SIZE, MessagesSyncTask,
    adaptive_sync_budget, multi_conversation_batch_size, next_batch_plan,
};
use crate::application::commands::AttentionState;

#[test]
fn max_sync_concurrency_is_never_zero() {
    assert_eq!(MessagesSyncTask::normalize_max_sync_concurrency(0), 1);
}

#[test]
fn max_sync_concurrency_preserves_mobile_budget() {
    assert_eq!(MessagesSyncTask::normalize_max_sync_concurrency(2), 2);
}

#[test]
fn multi_conversation_batch_preserves_default_and_mobile_budgets() {
    assert_eq!(multi_conversation_batch_size(DEFAULT_SYNC_CONCURRENCY), 64);
    assert_eq!(multi_conversation_batch_size(2), 32);
    assert_eq!(
        multi_conversation_batch_size(MessagesSyncTask::normalize_max_sync_concurrency(0)),
        16,
    );
}

#[test]
fn multi_conversation_batch_caps_custom_and_overflow_budgets() {
    assert_eq!(multi_conversation_batch_size(6), 96);
    for concurrency in [7, 8, 100, usize::MAX / 16, usize::MAX] {
        assert_eq!(
            multi_conversation_batch_size(concurrency),
            MAX_MULTI_CONVERSATION_BATCH_SIZE,
            "custom concurrency {concurrency} must obey the server request cap",
        );
    }
}

#[test]
fn capped_batch_planner_drains_every_target_without_exceeding_the_wire_budget() {
    let targets: Vec<String> = (0..237).map(|index| format!("owned-{index}")).collect();
    for in_background in [false, true] {
        let mut remaining = targets.clone();
        let (effective_batch_size, _) = adaptive_sync_budget(
            in_background,
            multi_conversation_batch_size(usize::MAX),
            100,
        );
        assert_eq!(effective_batch_size, if in_background { 50 } else { 100 });
        let attention = AttentionState::default();
        let mut drained = Vec::new();
        while !remaining.is_empty() {
            let batch = next_batch_plan(&mut remaining, &attention, effective_batch_size);
            assert!(!batch.is_empty());
            assert!(batch.len() <= effective_batch_size);
            assert!(batch.len() <= MAX_MULTI_CONVERSATION_BATCH_SIZE);
            drained.extend(batch);
        }
        assert_eq!(
            drained, targets,
            "no target can be lost or duplicated by clamping"
        );
    }
}

#[test]
fn background_budget_halves_batch_and_page() {
    // I9：后台降配（批/页减半、下限 1）；前台全速。
    assert_eq!(adaptive_sync_budget(false, 64, 100), (64, 100));
    assert_eq!(adaptive_sync_budget(true, 64, 100), (32, 50));
    assert_eq!(adaptive_sync_budget(true, 1, 1), (1, 1));
}

#[test]
fn foreground_conversation_preempts_next_batch_alone() {
    // I8：P0 前台单飞抢占；其余按可见/近期/长尾排序有界成批。
    let mut attention = AttentionState::default();
    attention.open_timeline("fg");
    attention.set_visible(["visible-1", "visible-2"]);

    let mut remaining = vec![
        "ambient".to_string(),
        "visible-1".to_string(),
        "fg".to_string(),
        "visible-2".to_string(),
    ];

    let first = next_batch_plan(&mut remaining, &attention, 2);
    assert_eq!(first, vec!["fg".to_string()], "P0 must go alone first");

    let second = next_batch_plan(&mut remaining, &attention, 2);
    assert_eq!(
        second,
        vec!["visible-1".to_string(), "visible-2".to_string()]
    );

    let third = next_batch_plan(&mut remaining, &attention, 2);
    assert_eq!(third, vec!["ambient".to_string()]);
    assert!(remaining.is_empty());
}

#[test]
fn mid_run_timeline_open_reorders_remaining_batches() {
    // I8：批中途 open_timeline → 下一批用最新注意力重排，新前台立即优先。
    let mut remaining = vec![
        "cold-1".to_string(),
        "cold-2".to_string(),
        "cold-3".to_string(),
    ];
    let idle = AttentionState::default();
    let first = next_batch_plan(&mut remaining, &idle, 2);
    assert_eq!(first.len(), 2);

    // 用户此刻打开 cold-3 → 新注意力快照下 cold-3 抢占下一批并单飞。
    let mut focused = AttentionState::default();
    focused.open_timeline("cold-3");
    let preempted = next_batch_plan(&mut remaining, &focused, 2);
    assert_eq!(preempted, vec!["cold-3".to_string()]);
}
