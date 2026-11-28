use super::*;
use serde_json::json;

fn card(message_id: &str, refresh_on: serde_json::Value, interval: u32) -> ViewerCard {
    let contribution: UiContribution = crate::domain::content::policy::json::from_value(json!({
        "kind": "message-content", "id": "example.poll.card", "schemaVersion": 1,
        "requiredPermissions": [], "entityPath": "/pollId", "schema": {"title": "t"},
        "viewerState": {"operation": "example.poll.view", "input": {"pollId": "/pollId"},
                        "refreshOn": refresh_on, "minIntervalMs": interval}
    }))
    .unwrap();
    contribution
        .viewer_state
        .as_ref()
        .unwrap()
        .validate()
        .unwrap();
    ViewerCard {
        message_id: message_id.into(),
        conversation_id: "group-1".into(),
        message: crate::domain::content::policy::json::from_value(json!({
            "pluginId": "example.poll", "contributionId": "example.poll.card",
            "schemaVersion": 1, "summary": "s", "payload": {"pollId": "p-1"}
        }))
        .unwrap(),
        contribution: Some(contribution),
    }
}
fn layer(version: u64, based_on: Option<u64>) -> PluginMessageState {
    PluginMessageState {
        version,
        based_on_version: based_on,
        values: Default::default(),
    }
}
#[allow(non_snake_case)]
fn BOTH() -> serde_json::Value {
    json!(["present", "sharedVersion"])
}

#[test]
fn a_presented_card_without_a_fresh_layer_is_read_once_per_version() {
    let mut s = ViewerSchedule::default();
    s.presented("u1", card("m1", BOTH(), 2000), 0);
    use ViewerDecision::*;
    use ViewerTrigger::*;
    assert_eq!(s.decide("u1", "m1", Present, None, 0, 0), Read);
    // Presented again while in flight: one request at a time, re-judged after.
    assert_eq!(s.decide("u1", "m1", Present, None, 0, 10), Skip);
    assert!(s.finished("u1", "m1", true, 100));
    // The read left no layer (an empty result) at the same versions: not read again.
    assert_eq!(s.decide("u1", "m1", Retry, None, 0, 100), Skip);
    assert_eq!(s.decide("u1", "m1", Present, None, 0, 5000), Skip);
    // A fresh layer needs nothing; a newer shared version does.
    let fresh = layer(0, Some(0));
    assert_eq!(s.decide("u1", "m1", Present, Some(&fresh), 0, 5000), Skip);
    assert_eq!(
        s.decide("u1", "m1", SharedVersion, Some(&fresh), 3, 5000),
        Read
    );
    assert!(!s.finished("u1", "m1", true, 5100));
    // The plugin answered with an older basedOnVersion: stale, but already read at v3.
    let lagging = layer(0, Some(2));
    assert_eq!(s.decide("u1", "m1", Present, Some(&lagging), 3, 9000), Skip);
    // An action wrote a new local layer (version 4): read again.
    let acted = layer(4, None);
    assert_eq!(s.decide("u1", "m1", Present, Some(&acted), 3, 9000), Read);
}

#[test]
fn reads_are_throttled_with_one_trailing_retry() {
    let mut s = ViewerSchedule::default();
    use ViewerDecision::*;
    use ViewerTrigger::*;
    s.presented("u1", card("m1", BOTH(), 2000), 0);
    assert_eq!(s.decide("u1", "m1", Present, None, 0, 1000), Read);
    s.finished("u1", "m1", true, 1200);
    let fresh = layer(0, Some(0));
    // A newer shared version 500 ms after the read started: wait for the interval.
    assert_eq!(
        s.decide("u1", "m1", SharedVersion, Some(&fresh), 1, 1500),
        RetryAt(3000)
    );
    assert_eq!(
        s.decide("u1", "m1", SharedVersion, Some(&fresh), 2, 1600),
        Skip,
        "one retry armed per card"
    );
    assert_eq!(s.decide("u1", "m1", Retry, Some(&fresh), 2, 3000), Read);
}

#[test]
fn failures_back_off_exponentially_up_to_a_minute() {
    let mut s = ViewerSchedule::default();
    use ViewerDecision::*;
    use ViewerTrigger::*;
    s.presented("u1", card("m1", BOTH(), 2000), 0);
    let mut now = 0;
    let mut waits = Vec::new();
    for _ in 0..7 {
        assert_eq!(s.decide("u1", "m1", Retry, None, 0, now), Read);
        s.finished("u1", "m1", false, now);
        match s.decide("u1", "m1", Present, None, 0, now) {
            RetryAt(at) => {
                waits.push(at - now);
                now = at;
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(waits, [4000, 8000, 16000, 32000, 60000, 60000, 60000]);
    // Success resets the backoff.
    assert_eq!(s.decide("u1", "m1", Retry, None, 0, now), Read);
    s.finished("u1", "m1", true, now);
}

#[test]
fn shared_version_triggers_need_the_trigger_and_a_recent_presentation() {
    let mut s = ViewerSchedule::default();
    use ViewerDecision::*;
    use ViewerTrigger::*;
    s.presented("u1", card("present-only", json!(["present"]), 1000), 0);
    s.presented("u1", card("both", BOTH(), 1000), 0);
    s.presented("u1", card("shared-only", json!(["sharedVersion"]), 1000), 0);
    let stale = layer(1, Some(1));
    assert_eq!(
        s.decide("u1", "present-only", SharedVersion, Some(&stale), 2, 10),
        Skip
    );
    assert_eq!(
        s.decide("u1", "shared-only", Present, Some(&stale), 2, 10),
        Skip
    );
    assert_eq!(
        s.decide("u1", "shared-only", SharedVersion, Some(&stale), 2, 10),
        Read
    );
    assert_eq!(
        s.decide("u1", "both", SharedVersion, Some(&stale), 2, RECENT_MS + 1),
        Skip,
        "not presented recently"
    );
    assert_eq!(
        s.decide("u1", "never-presented", Present, None, 0, 10),
        Skip
    );
}

#[test]
fn a_session_change_drops_everything() {
    let mut s = ViewerSchedule::default();
    use ViewerDecision::*;
    use ViewerTrigger::*;
    s.presented("u1", card("m1", BOTH(), 1000), 0);
    assert_eq!(s.decide("u1", "m1", Present, None, 0, 0), Read);
    assert_eq!(s.decide("u2", "m1", Present, None, 0, 0), Skip);
    s.presented("u2", card("m2", BOTH(), 1000), 0);
    assert!(s.card("u1", "m1").is_none());
    assert!(
        !s.finished("u1", "m1", true, 10),
        "the old session's result is ignored"
    );
    assert_eq!(s.decide("u2", "m1", Present, None, 0, 10), Skip);
    assert_eq!(s.decide("u2", "m2", Present, None, 0, 10), Read);
    assert!(s.recent("u1", None, 10).is_empty());
    assert_eq!(s.recent("u2", Some("example.poll"), 10).len(), 1);
    assert!(s.recent("u2", Some("other"), 10).is_empty());
}

#[test]
fn a_result_can_narrow_the_triggers_of_its_card() {
    let mut s = ViewerSchedule::default();
    use ViewerDecision::*;
    use ViewerTrigger::*;
    s.presented("u1", card("m1", BOTH(), 1000), 0);
    assert_eq!(s.decide("u1", "m1", Present, None, 0, 0), Read);
    s.finished("u1", "m1", true, 10);
    // A large group: the plugin keeps only presentation reads.
    s.narrow("u1", "m1", Some(vec![UiViewerRefresh::Present]));
    let stale = layer(0, Some(0));
    assert_eq!(
        s.decide("u1", "m1", SharedVersion, Some(&stale), 1, 5000),
        Skip
    );
    assert_eq!(s.decide("u1", "m1", Present, Some(&stale), 1, 5000), Read);
    s.finished("u1", "m1", true, 5010);
    // The next result says nothing: the declaration applies again.
    s.narrow("u1", "m1", None);
    assert_eq!(
        s.decide("u1", "m1", SharedVersion, Some(&stale), 2, 9000),
        Read
    );
}

#[test]
fn an_inert_card_is_remembered_but_never_read() {
    let mut s = ViewerSchedule::default();
    let mut inert = card("m1", BOTH(), 1000);
    inert.contribution = None;
    s.presented("u1", inert, 0);
    assert_eq!(
        s.decide("u1", "m1", ViewerTrigger::Present, None, 0, 0),
        ViewerDecision::Skip
    );
    assert_eq!(
        s.recent("u1", None, 10).len(),
        1,
        "announced when the catalog changes"
    );
    // Presented again once interactive: read.
    s.presented("u1", card("m1", BOTH(), 1000), 20);
    assert_eq!(
        s.decide("u1", "m1", ViewerTrigger::Present, None, 0, 20),
        ViewerDecision::Read
    );
}

#[test]
fn tracking_is_bounded_and_keeps_cards_in_flight() {
    let mut s = ViewerSchedule::default();
    s.presented("u1", card("first", BOTH(), 1000), 0);
    assert_eq!(
        s.decide("u1", "first", ViewerTrigger::Present, None, 0, 0),
        ViewerDecision::Read
    );
    for n in 0..MAX_CARDS + 10 {
        s.presented("u1", card(&format!("m{n}"), BOTH(), 1000), 1);
    }
    assert_eq!(s.entries.len(), MAX_CARDS);
    assert!(s.card("u1", "first").is_some(), "in flight, never evicted");
    assert!(s.card("u1", "m0").is_none());
}
