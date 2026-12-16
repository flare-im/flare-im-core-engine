use crate::domain::link::model::DeviceLinkState;
use flare_im_core_protocol::common::{Message, MessagePush};
use tokio::sync::RwLock;

use super::*;
use crate::application::commands::notification::{
    NotificationHandlerRegistry, NotificationInboundPipeline,
};
use crate::application::commands::{EventDeduper, MessageDeduper};
use crate::events::EventBus;
use crate::extension::metrics::MetricsRecorder;
use crate::infrastructure::protocol::DownlinkPayload;
use crate::infrastructure::transport::socket::PacketSender;
use crate::runtime::link::ReachProfile;

/// 一个装了送达确认的分发器（没有连接：确认只攒着，发不出去）。
fn wired(platform: &str) -> (Dispatcher, Arc<DeviceReach>, Arc<DeliveryAcks>) {
    let bus = EventBus::new();
    let reach = Arc::new(DeviceReach::new(ReachProfile::for_platform(platform)));
    let acks = Arc::new(DeliveryAcks::new(
        &crate::runtime::executor::PlatformTasks,
        Arc::new(PacketSender::new(Arc::new(tokio::sync::Mutex::new(None)))),
    ));
    let dispatcher = Dispatcher::new(
        bus.clone(),
        None,
        None,
        None,
        Arc::new(RwLock::new("me".to_string())),
        EventDeduper::new(Some(64)),
        NotificationInboundPipeline::new(
            Arc::new(NotificationHandlerRegistry::new()),
            MessageDeduper::new(Some(64)),
            bus,
        ),
        MetricsRecorder::disabled(),
    )
    .with_delivery_confirmation(reach.clone(), acks.clone());
    (dispatcher, reach, acks)
}

fn push(arrived: &[(&str, u64)]) -> DownlinkPayload {
    let messages = arrived
        .iter()
        .map(|(conversation, seq)| Message {
            server_id: format!("{conversation}-{seq}"),
            conversation_id: (*conversation).to_owned(),
            conversation_seq: *seq,
            sender_id: "peer".into(),
            ..Default::default()
        })
        .collect();
    DownlinkPayload::MessagePush(MessagePush {
        messages,
        notifications: Vec::new(),
    })
}

/// 实时到达的一批消息处理完后，各会话的最大 seq 进入送达确认。
#[tokio::test]
async fn a_live_push_is_confirmed_per_conversation() {
    let (dispatcher, _reach, acks) = wired("android");
    dispatcher
        .dispatch(push(&[("c1", 5), ("c1", 6), ("c2", 2)]))
        .await
        .unwrap();
    let confirmed = acks.pending_confirmations();
    assert_eq!(confirmed, vec![("c1".to_owned(), 6), ("c2".to_owned(), 2)]);
}

#[tokio::test]
async fn queued_push_waits_for_the_persistence_worker_before_confirming() {
    let (dispatcher, _reach, acks) = wired("android");
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    assert!(dispatcher.persist_tx.set(tx).is_ok());
    dispatcher.dispatch(push(&[("c1", 1)])).await.unwrap();
    let job = rx.try_recv().expect("pending persistence");
    assert!(acks.pending_confirmations().is_empty());
    dispatcher.persist_and_confirm(job).await;
    assert_eq!(acks.pending_confirmations(), vec![("c1".to_owned(), 1)]);
}

/// 谁确认谁负责提示：手机进了后台、没有后台展示方时，到达的消息照常处理但不确认；接上展示方
/// 之后才确认。
#[tokio::test]
async fn a_backgrounded_phone_does_not_confirm_without_a_presenter() {
    let (dispatcher, reach, acks) = wired("ios");
    reach.set_foreground(false);
    dispatcher.dispatch(push(&[("c1", 7)])).await.unwrap();
    assert!(acks.pending_confirmations().is_empty());

    reach.set_background_presenter(true);
    dispatcher.dispatch(push(&[("c1", 8)])).await.unwrap();
    assert_eq!(acks.pending_confirmations(), vec![("c1".to_owned(), 8)]);
}

/// 确认了的消息记进提示台账（按会话的合并键）：同一条的推送再到达时不再响。没确认的（后台没有
/// 展示方）不记，推送照常提示。
#[tokio::test]
async fn confirmed_deliveries_are_recorded_as_alerts() {
    use crate::runtime::notification::{AlertLedger, AlertSkip, conversation_collapse_id};

    let (dispatcher, reach, _acks) = wired("android");
    let ledger = Arc::new(AlertLedger::new());
    ledger.scope("0");
    let dispatcher = dispatcher.with_alert_ledger(ledger.clone());
    dispatcher.dispatch(push(&[("c1", 5)])).await.unwrap();
    assert_eq!(
        ledger.claim_alert(&conversation_collapse_id("0", "c1"), 5, false),
        Err(AlertSkip::AlreadyAlerted)
    );

    reach.set_foreground(false);
    dispatcher.dispatch(push(&[("c2", 3)])).await.unwrap();
    assert_eq!(
        ledger.claim_alert(&conversation_collapse_id("0", "c2"), 3, false),
        Ok(()),
        "没确认的由推送提示"
    );
}

/// r16（R3）：确认即负责（I1）。帧在前台到达，落库之前手机切到后台、没有后台展示方：本进程已经
/// 提示不了，就不能确认，也不能记成「已提示」。否则服务端不交接给推送，推送重投也被台账拦下，
/// 这条提示丢失。
#[tokio::test]
#[ignore = "B0 red test (R3): enable in B1"]
async fn backgrounding_before_persistence_leaves_the_alert_to_push() {
    use crate::runtime::notification::{AlertLedger, conversation_collapse_id};

    let (dispatcher, reach, acks) = wired("android");
    let ledger = Arc::new(AlertLedger::new());
    ledger.scope("0");
    let dispatcher = dispatcher.with_alert_ledger(ledger.clone());
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    assert!(dispatcher.persist_tx.set(tx).is_ok());
    dispatcher.dispatch(push(&[("c1", 1)])).await.unwrap();
    let job = rx.try_recv().expect("pending persistence");

    reach.set_foreground(false);
    dispatcher.persist_and_confirm(job).await;
    assert!(
        acks.pending_confirmations().is_empty(),
        "R3: confirmed {:?} although the phone went to the background without a presenter before the alert was decided",
        acks.pending_confirmations()
    );
    assert_eq!(
        ledger.claim_alert(&conversation_collapse_id("0", "c1"), 1, false),
        Ok(()),
        "R3: the ledger recorded an alert that was never shown, so the push copy would be skipped"
    );
}

/// 托管应答之后才到的帧不确认，哪怕在前台时到达的帧会被确认。
#[tokio::test]
async fn nothing_is_confirmed_after_the_parking_ack() {
    let (dispatcher, reach, acks) = wired("ios");
    reach.begin_parking();
    reach.on_state_ack(DeviceLinkState::Parking);
    dispatcher.dispatch(push(&[("c1", 9)])).await.unwrap();
    assert!(acks.pending_confirmations().is_empty());
}

#[test]
fn the_highest_seq_per_conversation_is_confirmed() {
    let delivered = highest_seqs([("c1", 9), ("c2", 4), ("c1", 7), ("", 11), ("c3", 0)]);
    assert_eq!(delivered, vec![("c1".to_owned(), 9), ("c2".to_owned(), 4)]);
    assert!(highest_seqs(std::iter::empty()).is_empty());
}

#[test]
fn only_message_events_name_a_delivery() {
    let message = Event {
        payload: Some(EventPayload::Message(
            flare_im_core_protocol::common::Message {
                conversation_id: "c1".into(),
                conversation_seq: 12,
                ..Default::default()
            },
        )),
        ..Default::default()
    };
    assert_eq!(arrived_message(&message), Some(("c1", 12)));

    let read = Event {
        conversation_id: "c1".into(),
        conversation_seq: 13,
        payload: Some(EventPayload::Read(Default::default())),
        ..Default::default()
    };
    assert_eq!(arrived_message(&read), None);
    assert_eq!(arrived_message(&Event::default()), None);
}
