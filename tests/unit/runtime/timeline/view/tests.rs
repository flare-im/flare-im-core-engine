use flare_im_core_protocol_grpc_types::common::{Message as ProtoMessage, SendAck};

use super::{
    ForegroundPullGuard, MessageRef, TimelineViewRegistration, TimelineWindow, ViewRefreshTarget,
    ViewRegistrations, view_refresh_plan,
};
use crate::domain::IMMessage;
use crate::domain::sync::model::{
    SyncReason, SyncRunContext, SyncScope, SyncTrigger, SyncVisibility,
};
use crate::events::{MessageEvent, SdkEvent, SyncNotify, SyncPhase};

#[test]
fn foreground_pull_guard_dedups_in_flight_and_releases_on_finish() {
    // I5：同会话在途去重；完成后释放可再次补拉；不同会话互不影响。
    let guard = ForegroundPullGuard::default();
    assert!(guard.try_begin("c1"));
    assert!(!guard.try_begin("c1"), "in-flight pull must dedupe");
    assert!(guard.try_begin("c2"), "other conversations are independent");
    guard.finish("c1");
    assert!(guard.try_begin("c1"), "finished pull frees the slot");
}

#[test]
fn message_batch_refresh_plan_carries_live_messages_only() {
    let event = SdkEvent::Message(MessageEvent::ReceivedBatch {
        messages: vec![
            IMMessage::try_from(ProtoMessage {
                conversation_id: "c1".into(),
                ..Default::default()
            })
            .unwrap(),
            IMMessage::try_from(ProtoMessage {
                conversation_id: "c2".into(),
                ..Default::default()
            })
            .unwrap(),
        ],
    });
    let plan = view_refresh_plan(&event).expect("message event refreshes views");
    assert!(plan.reread.is_none());
    assert!(plan.rows.is_empty());
    assert!(plan.refresh_conversation_lists);
    assert_eq!(plan.live.len(), 2);
}

#[test]
fn send_ack_rereads_the_acked_row_by_its_client_id() {
    let event = SdkEvent::Message(MessageEvent::SendAck {
        ack: Box::new(SendAck {
            conversation_id: "c1".into(),
            client_msg_id: "cm-1".into(),
            ..Default::default()
        }),
    });
    let plan = view_refresh_plan(&event).expect("ack refreshes views");
    assert_eq!(
        plan.rows,
        vec![MessageRef {
            conversation_id: Some("c1".into()),
            message_id: "cm-1".into(),
        }]
    );
    assert!(plan.reread.is_none());
}

#[test]
fn an_event_without_a_message_id_rereads_the_window_range() {
    let event = SdkEvent::Message(MessageEvent::Recalled {
        conversation_id: "c1".into(),
        event: Default::default(),
    });
    let plan = view_refresh_plan(&event).expect("recall refreshes views");
    assert!(plan.rows.is_empty());
    let target = plan.reread.expect("window range reread");
    assert!(target.matches_timeline("c1"));
    assert!(!target.matches_timeline("c2"));
}

#[test]
fn typing_does_not_touch_timelines() {
    let event = SdkEvent::Message(MessageEvent::Typing {
        conversation_id: "c1".into(),
        event: Default::default(),
    });
    let plan = view_refresh_plan(&event).expect("typing refreshes lists");
    assert!(plan.live.is_empty() && plan.rows.is_empty());
    assert!(plan.reread.is_none() && plan.headers.is_none());
}

#[test]
fn sync_finish_rereads_all_views() {
    let event = SdkEvent::Sync(SyncNotify::Finished {
        run: SyncRunContext::new(
            SyncTrigger::Manual,
            SyncScope::Global,
            SyncVisibility::Silent,
            SyncReason::UserRequested,
        ),
        phase: SyncPhase::Background,
    });
    let plan = view_refresh_plan(&event).expect("sync finish refreshes views");
    assert_eq!(plan.reread, Some(ViewRefreshTarget::All));
}

#[test]
fn refresh_target_merge_unions_conversation_targets() {
    let mut target = ViewRefreshTarget::Conversations(["c1".to_string()].into_iter().collect());

    target.merge(ViewRefreshTarget::Conversations(
        ["c1".to_string(), "c2".to_string()].into_iter().collect(),
    ));

    assert!(target.matches_timeline("c1"));
    assert!(target.matches_timeline("c2"));
    assert!(!target.matches_timeline("c3"));
}

#[test]
fn refresh_target_merge_all_dominates() {
    let mut target = ViewRefreshTarget::Conversations(["c1".to_string()].into_iter().collect());
    target.merge(ViewRefreshTarget::All);
    assert_eq!(target, ViewRefreshTarget::All);

    target.merge(ViewRefreshTarget::Conversations(
        ["c2".to_string()].into_iter().collect(),
    ));
    assert_eq!(target, ViewRefreshTarget::All);
}

#[test]
fn timeline_registry_replaces_same_conversation_and_caps_oldest() {
    let mut views = ViewRegistrations::default();
    for index in 0..9 {
        views.insert_timeline(
            format!("timeline:{index}"),
            registration(&format!("c{index}"), index),
        );
    }

    assert_eq!(views.timelines.len(), 8);
    assert!(!views.timelines.contains_key("timeline:0"));

    views.insert_timeline("timeline:replacement".to_string(), registration("c8", 10));

    assert_eq!(views.timelines.len(), 8);
    assert!(!views.timelines.contains_key("timeline:8"));
    assert!(views.timelines.contains_key("timeline:replacement"));
}

fn registration(conversation_id: &str, order: u64) -> TimelineViewRegistration {
    TimelineViewRegistration {
        page_size: 50,
        order,
        revision: 1,
        freshness: Default::default(),
        cached_open: false,
        pending_anchor: None,
        window: TimelineWindow {
            conversation_id: conversation_id.to_string(),
            conversation: None,
            messages: Vec::new(),
            has_older: false,
            attached_to_latest: true,
            anchor_key: None,
        },
    }
}
