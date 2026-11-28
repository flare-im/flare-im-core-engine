use super::*;

fn conv(id: &str) -> ConvergenceTarget {
    ConvergenceTarget::Conversation(id.to_string())
}

#[test]
fn priority_follows_attention_foreground_visible_recent_other() {
    let mut a = AttentionState::default();
    a.open_timeline("c-fg");
    a.set_visible(["c-vis-1", "c-vis-2"]);
    a.mark_recent("c-recent");

    assert_eq!(
        a.priority_for(&conv("c-fg")),
        ConvergencePriority::P0Foreground
    );
    assert_eq!(
        a.priority_for(&conv("c-vis-1")),
        ConvergencePriority::P1VisibleWindow
    );
    assert_eq!(
        a.priority_for(&conv("c-recent")),
        ConvergencePriority::P2Recent
    );
    assert_eq!(
        a.priority_for(&conv("c-cold")),
        ConvergencePriority::P3Ambient
    );
    assert_eq!(
        a.priority_for(&ConvergenceTarget::Global),
        ConvergencePriority::P3Ambient
    );
}

#[test]
fn pop_next_returns_foreground_first_regardless_of_insert_order() {
    let mut s = ConvergenceScheduler::new(16);
    s.enqueue(conv("cold-1"));
    s.enqueue(conv("cold-2"));
    s.enqueue(conv("fg")); // 最后入队，但它是前台
    s.attention_mut().open_timeline("fg");

    assert_eq!(s.pop_next(), Some(conv("fg")));
}

#[test]
fn opening_timeline_bumps_that_conversation_to_front() {
    let mut s = ConvergenceScheduler::new(16);
    s.enqueue(conv("a"));
    s.enqueue(conv("b"));
    // 未开会话时按 P3 平级，开 b 后 b 升 P0 优先弹出。
    s.attention_mut().open_timeline("b");
    assert_eq!(s.pop_next(), Some(conv("b")));
    assert_eq!(s.pop_next(), Some(conv("a")));
    assert_eq!(s.pop_next(), None);
}

#[test]
fn bounded_backpressure_high_priority_evicts_low_and_low_is_rejected() {
    let mut s = ConvergenceScheduler::new(2);
    assert!(s.enqueue(conv("cold-1"))); // P3
    assert!(s.enqueue(conv("cold-2"))); // P3, 满
    // 前台会话（P0）应逐出一个 P3 冷会话被接纳。
    s.attention_mut().open_timeline("fg");
    assert!(s.enqueue(conv("fg")));
    assert_eq!(s.pending_len(), 2);
    // 再来一个冷会话（P3），队列满且它不高于最差项 → 拒绝（背压）。
    assert!(!s.enqueue(conv("cold-3")));
    assert_eq!(s.pending_len(), 2);
    // 前台仍最先弹出。
    assert_eq!(s.pop_next(), Some(conv("fg")));
}

#[test]
fn enqueue_dedups_targets() {
    let mut s = ConvergenceScheduler::new(8);
    assert!(s.enqueue(conv("a")));
    assert!(s.enqueue(conv("a")));
    assert_eq!(s.pending_len(), 1);
}

#[test]
fn shared_attention_registry_seeds_scheduler_priority() {
    let reg = AttentionRegistry::new();
    reg.open_timeline("fg");
    reg.set_visible(["vis"]);
    // 快照播种：调度器据引擎共享注意力排序，前台/可见优先。
    let mut s = ConvergenceScheduler::with_attention(16, reg.snapshot());
    s.enqueue(conv("cold"));
    s.enqueue(conv("fg"));
    s.enqueue(conv("vis"));
    assert_eq!(s.pop_next(), Some(conv("fg"))); // P0
    assert_eq!(s.pop_next(), Some(conv("vis"))); // P1
    assert_eq!(s.pop_next(), Some(conv("cold"))); // P3
    // 快照与后续 registry 变更解耦。
    reg.close_timeline("fg");
    assert_eq!(
        reg.snapshot().priority_for(&conv("fg")),
        ConvergencePriority::P3Ambient
    );
}

#[test]
fn close_timeline_clears_only_matching_foreground() {
    let mut a = AttentionState::default();
    a.open_timeline("x");
    a.close_timeline("y"); // 非当前前台，不影响
    assert_eq!(
        a.priority_for(&conv("x")),
        ConvergencePriority::P0Foreground
    );
    a.close_timeline("x");
    assert_eq!(a.priority_for(&conv("x")), ConvergencePriority::P3Ambient);
}
