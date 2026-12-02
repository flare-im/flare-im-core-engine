use super::*;
use serde_json::{Value, json};

#[test]
fn timeline_delta_carries_rows_by_key_and_omits_absent_fields() {
    let update = ViewUpdate {
        view_id: "timeline-1".to_string(),
        revision: 3,
        kind: ViewUpdateKind::Delta,
        snapshot: None,
        delta: Some(ViewDelta::Timeline {
            prepend: Vec::new(),
            append: Vec::new(),
            upsert: Vec::new(),
            remove: vec!["cm-1".to_string()],
            reorder: None,
            has_older: true,
            has_newer: false,
            attached_to_latest: true,
            conversation: None,
        }),
    };

    let value = serde_json::to_value(update).expect("view update serializes");

    assert_eq!(value["viewId"], json!("timeline-1"));
    assert_eq!(value["revision"], json!(3));
    assert_eq!(value["kind"], json!("delta"));
    assert!(value.get("snapshot").is_none());

    let delta = value
        .get("delta")
        .and_then(Value::as_object)
        .expect("delta object");
    assert_eq!(delta.get("viewType"), Some(&json!("timeline")));
    assert_eq!(delta.get("remove"), Some(&json!(["cm-1"])));
    assert_eq!(delta.get("prepend"), Some(&json!([])));
    assert_eq!(delta.get("hasOlder"), Some(&json!(true)));
    assert_eq!(delta.get("hasNewer"), Some(&json!(false)));
    assert_eq!(delta.get("attachedToLatest"), Some(&json!(true)));
    assert!(delta.get("conversation").is_none());
    assert!(delta.get("reorder").is_none());
    assert!(delta.get("ops").is_none());
}

#[test]
fn open_timeline_view_request_reads_an_optional_anchor() {
    let plain: OpenTimelineViewRequest =
        crate::domain::content::policy::json::from_value(json!({ "conversationId": "c1" }))
            .expect("decodes");
    assert_eq!(plain.message_limit, 40);
    assert!(plain.anchor.is_none());

    let anchored: OpenTimelineViewRequest =
        crate::domain::content::policy::json::from_value(json!({
            "conversationId": "c1",
            "messageLimit": 40,
            "anchor": { "messageId": "srv-123", "seq": 81234 }
        }))
        .expect("decodes");
    assert_eq!(
        anchored.anchor,
        Some(TimelineAnchor {
            message_id: Some("srv-123".to_string()),
            seq: Some(81234),
        })
    );
}

#[test]
fn timeline_view_snapshot_carries_the_window_state() {
    let snapshot = ViewSnapshot::Timeline(TimelineViewSnapshot {
        conversation: None,
        messages: Vec::new(),
        has_older: false,
        has_newer: true,
        attached_to_latest: false,
        freshness: None,
        anchor_key: Some("cm-7".to_string()),
    });
    let value = serde_json::to_value(snapshot).expect("snapshot serializes");
    assert_eq!(value["viewType"], json!("timeline"));
    assert_eq!(
        value["data"],
        json!({
            "messages": [],
            "hasOlder": false,
            "hasNewer": true,
            "attachedToLatest": false,
            "anchorKey": "cm-7"
        })
    );
}

#[test]
fn timeline_snapshot_omits_absent_conversation() {
    let snapshot = ConversationTimelineSnapshot {
        conversation: None,
        messages: Vec::new(),
        has_more: false,
        freshness: Default::default(),
    };

    let value = serde_json::to_value(snapshot).expect("timeline snapshot serializes");

    assert!(value.get("conversation").is_none());
    assert_eq!(value["messages"], json!([]));
    assert_eq!(value["hasMore"], json!(false));
    assert_eq!(
        value["freshness"],
        json!({
            "localVersion": null, "lastSyncedAt": null, "firstSyncComplete": false
        })
    );
    let previous: ConversationTimelineSnapshot = serde_json::from_value(json!({
        "messages": [], "hasMore": false
    }))
    .expect("existing snapshots default freshness");
    assert_eq!(previous.freshness, TimelineFreshness::default());
}
