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

/// R5：没有 seq 的个人通知按消息 ID 确认。B3 起引擎按消息各出一条通知（前台横幅、后台系统通知），
/// 所以与带 seq 的消息同一规则：提示面在就确认，前后台都一样。
#[tokio::test]
async fn a_personal_notice_is_confirmed_by_its_message_id_whenever_this_process_alerts() {
    let notice = |id: &str| Message {
        server_id: id.to_owned(),
        conversation_id: "inbox:me".into(),
        conversation_seq: 0,
        sender_id: "system".into(),
        ..Default::default()
    };
    let (dispatcher, reach, acks) = wired("android");
    dispatcher
        .dispatch(DownlinkPayload::MessagePush(MessagePush {
            messages: Vec::new(),
            notifications: vec![notice("n-1")],
        }))
        .await
        .unwrap();
    assert_eq!(
        acks.pending_message_ids(),
        vec![("inbox:me".to_owned(), vec!["n-1".to_owned()])]
    );
    assert!(acks.pending_confirmations().is_empty());
    acks.flush().await;

    reach.set_foreground(false);
    reach.set_background_presenter(true);
    let mut both = push(&[("c1", 4)]);
    if let DownlinkPayload::MessagePush(push) = &mut both {
        push.notifications.push(notice("n-2"));
    }
    dispatcher.dispatch(both).await.unwrap();
    assert_eq!(
        acks.pending_message_ids(),
        vec![("inbox:me".to_owned(), vec!["n-2".to_owned()])]
    );
    assert_eq!(acks.pending_confirmations(), vec![("c1".to_owned(), 4)]);
    acks.flush().await;

    // 后台没有展示方：本进程什么都提示不了，带不带 seq 都不确认。
    reach.set_background_presenter(false);
    dispatcher
        .dispatch(DownlinkPayload::MessagePush(MessagePush {
            messages: Vec::new(),
            notifications: vec![notice("n-3")],
        }))
        .await
        .unwrap();
    assert!(acks.pending_message_ids().is_empty());
}

/// r16（R3）：确认即负责（I1）。帧在前台到达，落库之前手机切到后台、没有后台展示方：本进程已经
/// 提示不了，就不能确认，服务端交接给推送。台账不记确认（只记真提示与有意不响），见
/// `notification/center` 的测试。
#[tokio::test]
async fn backgrounding_before_persistence_leaves_the_alert_to_push() {
    let (dispatcher, reach, acks) = wired("android");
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

/// 带 seq 的按会话取最大 seq；没有 seq 的按消息 ID 记；两样都没有、没有会话的略过。
#[test]
fn the_highest_seq_and_seq_less_message_ids_per_conversation_are_confirmed() {
    let delivered = deliveries([
        ("c1", 9, "m-9"),
        ("c2", 4, "m-4"),
        ("c1", 7, "m-7"),
        ("", 11, "m-11"),
        ("c3", 0, ""),
        ("inbox", 0, "n-1"),
    ]);
    let at = |conversation_id: &str, seq: u64, message_ids: &[&str]| Delivery {
        conversation_id: conversation_id.to_owned(),
        seq,
        message_ids: message_ids.iter().map(|id| (*id).to_owned()).collect(),
    };
    assert_eq!(
        delivered,
        vec![at("c1", 9, &[]), at("c2", 4, &[]), at("inbox", 0, &["n-1"])]
    );
    assert!(deliveries(std::iter::empty()).is_empty());
}

#[test]
fn only_message_events_name_a_delivery() {
    let message = Event {
        payload: Some(EventPayload::Message(
            flare_im_core_protocol::common::Message {
                server_id: "m-12".into(),
                conversation_id: "c1".into(),
                conversation_seq: 12,
                ..Default::default()
            },
        )),
        ..Default::default()
    };
    assert_eq!(arrived_message(&message), Some(("c1", 12, "m-12")));

    let read = Event {
        conversation_id: "c1".into(),
        conversation_seq: 13,
        payload: Some(EventPayload::Read(Default::default())),
        ..Default::default()
    };
    assert_eq!(arrived_message(&read), None);
    assert_eq!(arrived_message(&Event::default()), None);
}
