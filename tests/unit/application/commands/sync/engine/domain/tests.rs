use super::*;
use crate::domain::sync::model::{ConvergencePriority, DomainPhase, SyncTrigger, SyncVisibility};

#[test]
fn priority_orders_foreground_before_ambient() {
    let mut lanes = [
        ConvergencePriority::P3Ambient,
        ConvergencePriority::P0Foreground,
        ConvergencePriority::P2Recent,
        ConvergencePriority::P1VisibleWindow,
    ];
    lanes.sort();
    assert_eq!(
        lanes,
        [
            ConvergencePriority::P0Foreground,
            ConvergencePriority::P1VisibleWindow,
            ConvergencePriority::P2Recent,
            ConvergencePriority::P3Ambient,
        ]
    );
}

#[test]
fn domain_id_is_open_set_hashable() {
    use std::collections::HashSet;
    let mut set = HashSet::new();
    set.insert(DomainId::new("im.messages"));
    set.insert(DomainId::new("example.items"));
    set.insert(DomainId::new("example.items"));
    assert_eq!(set.len(), 2);
    assert!(set.contains(&DomainId::new("im.messages")));
}

#[test]
fn domain_cursor_empty_vs_at() {
    assert!(DomainCursor::empty().is_empty());
    assert!(!DomainCursor::at("global-42").is_empty());
}

#[test]
fn lane_spec_declares_trigger_dimension() {
    let lane = LaneSpec {
        phase: DomainPhase::Foreground,
        priority: ConvergencePriority::P0Foreground,
        visibility: SyncVisibility::Silent,
        trigger: SyncTrigger::Reconnect,
    };

    assert_eq!(lane.trigger, SyncTrigger::Reconnect);
}

#[test]
fn domain_context_can_be_detached_for_pure_router_tests() {
    let context = SyncDomainContext::detached();

    assert!(context.user_id.is_none());
    assert!(context.store.is_none());
    assert!(context.bus.is_none());
}
