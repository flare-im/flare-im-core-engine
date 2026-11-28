use super::*;

fn stamp(conversation_id: &str, version: u64) -> ConversationVersion {
    ConversationVersion {
        conversation_id: conversation_id.to_string(),
        version,
    }
}

#[test]
fn empty_known_versions_return_all_current_versions() {
    let response = SyncConversationSummariesResponse::from_current_versions(
        &[],
        [stamp("c2", 3), stamp("c1", 1)],
    );

    assert_eq!(
        response.changed_conversations,
        vec![stamp("c1", 1), stamp("c2", 3)]
    );
}

#[test]
fn only_missing_or_newer_versions_are_changed() {
    let response = SyncConversationSummariesResponse::from_current_versions(
        &[stamp("c1", 1), stamp("c2", 10), stamp("c2", 9)],
        [stamp("c1", 2), stamp("c2", 10), stamp("c3", 0)],
    );

    assert_eq!(
        response.changed_conversations,
        vec![stamp("c1", 2), stamp("c3", 0)]
    );
}

#[test]
fn startup_home_sync_request_defaults_to_fast_home_plus_background_convergence() {
    let request = StartupHomeSyncRequest::default();

    assert_eq!(request.conversation_limit, 100);
    assert!(request.start_background_convergence);
    assert!(!request.backfill_visible_histories);
    assert_eq!(request.history_backfill_limit, 500);
    assert_eq!(request.history_backfill_max_pages_per_conversation, 128);
    assert_eq!(request.history_backfill_max_conversations, 100);
}

#[test]
fn startup_home_sync_request_uses_camel_case_wire_fields() {
    let value = serde_json::to_value(StartupHomeSyncRequest::default())
        .expect("startup request serializes");

    assert!(value.get("conversationLimit").is_some());
    assert!(value.get("startBackgroundConvergence").is_some());
    assert!(value.get("backfillVisibleHistories").is_some());
    assert!(
        value
            .get("historyBackfillMaxPagesPerConversation")
            .is_some()
    );
    assert!(value.get("history_backfill_limit").is_none());
}
