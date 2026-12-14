use super::SyncPolicy;
use crate::domain::sync::model::event::EventType;

#[test]
fn critical_event_query_plan_includes_retention_lifecycle_events() {
    let event_types = SyncPolicy::critical_event_query_plan().event_types;
    assert!(event_types.contains(&EventType::EventMessageRetentionScheduled));
    assert!(event_types.contains(&EventType::EventMessageRetentionExpired));
    assert!(event_types.contains(&EventType::EventMessageRetentionPurged));
}

#[test]
fn critical_event_query_plan_includes_plugin_shared_state() {
    let event_types = SyncPolicy::critical_event_query_plan().event_types;
    assert!(event_types.contains(&EventType::EventMessagePluginState));
}

#[test]
fn delete_visibility_respects_private_target_user() {
    let visible = SyncPolicy::evaluate_delete_visibility("u1", 1, Some("u1"));
    let hidden = SyncPolicy::evaluate_delete_visibility("u2", 1, Some("u1"));

    assert!(visible.apply_to_current_user);
    assert!(!hidden.apply_to_current_user);
}

#[test]
fn cursor_selection_forces_full_sync_when_local_empty() {
    let decision = SyncPolicy::select_conversation_cursor_ms(Some(10), Some(20), 0);

    assert_eq!(decision.selected_cursor_ms, None);
    assert!(!decision.drop_local_incremental_cursor);
    assert!(decision.force_full_sync);
}

#[test]
fn cursor_selection_drops_local_incremental_when_remote_missing() {
    let decision = SyncPolicy::select_conversation_cursor_ms(Some(10), None, 5);

    assert_eq!(decision.selected_cursor_ms, None);
    assert!(decision.drop_local_incremental_cursor);
    assert!(!decision.force_full_sync);
}

#[test]
fn offline_summary_cursor_tracks_only_this_devices_applied_watermark() {
    for remote in [5, 10, 20] {
        let decision = SyncPolicy::select_conversation_cursor_ms(Some(10), Some(remote), 5);
        assert_eq!(decision.selected_cursor_ms, Some(10));
        assert!(!decision.force_full_sync);
    }
}

#[test]
fn offline_summary_cursor_requires_a_local_checkpoint_even_with_cached_rows() {
    let decision = SyncPolicy::select_conversation_cursor_ms(None, Some(20), 5);
    assert_eq!(decision.selected_cursor_ms, None);
    assert!(decision.force_full_sync);
}
