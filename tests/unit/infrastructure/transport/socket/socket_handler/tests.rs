use super::*;
use crate::application::commands::notification::{
    NotificationHandlerRegistry, NotificationInboundPipeline,
};
use crate::application::commands::{EventDeduper, MessageDeduper};
use crate::events::EventBus;
use crate::extension::metrics::MetricsRecorder;
use crate::runtime::link::{ConnectionEpoch, DeviceReach, LinkSignals, ReachProfile};
use crate::runtime::{Dispatcher, LinkInbound};
use flare_im_core_protocol::common::DeviceAppState;
use flare_im_transport::protocol::{Reliability, builder, frame_with_system_command};
use tokio::sync::RwLock;

struct SocketFixture {
    handler: SocketHandler,
    answers: Arc<crate::infrastructure::transport::socket::EventAnswers>,
    signals: tokio::sync::mpsc::Receiver<LinkSignal>,
    epoch: ConnectionEpoch,
    reach: Arc<DeviceReach>,
    dispatcher: Arc<Dispatcher>,
}

fn handler(bus: &EventBus) -> SocketFixture {
    let dispatcher = Arc::new(Dispatcher::new(
        bus.clone(),
        None,
        None,
        None,
        Arc::new(RwLock::new("u1".to_string())),
        EventDeduper::new(Some(64)),
        NotificationInboundPipeline::new(
            Arc::new(NotificationHandlerRegistry::new()),
            MessageDeduper::new(Some(64)),
            bus.clone(),
        ),
        MetricsRecorder::disabled(),
    ));
    let (signals, rx) = LinkSignals::channel(8);
    let epoch = signals.epoch().clone();
    let current = epoch.advance();
    let reach = Arc::new(DeviceReach::new(ReachProfile::for_platform("ios")));
    let answers = Arc::new(crate::infrastructure::transport::socket::EventAnswers::default());
    SocketFixture {
        handler: SocketHandler::new(
            Arc::new(LinkInbound::new(dispatcher.clone(), epoch.clone())),
            current,
            Arc::new(signals),
            reach.clone(),
            answers.clone(),
        ),
        answers,
        signals: rx,
        epoch,
        reach,
        dispatcher,
    }
}

fn device_state_ack(state: DeviceAppState) -> Frame {
    ack_frame(state, false)
}

fn ack_frame(state: DeviceAppState, other_device_attentive: bool) -> Frame {
    let ack = DeviceStateAck {
        state: state as i32,
        server_time: 1_700_000_000_000,
        other_device_attentive,
    };
    frame_with_system_command(
        builder::device_state_ack(ack.encode_to_vec()),
        Reliability::AtLeastOnce,
    )
}

/// X5：状态未指定的应答不应答上报，只说别的设备在不在用；应答上报的那种不改这一位。
#[tokio::test]
async fn an_unsolicited_ack_tells_whether_another_device_is_attentive() {
    use crate::runtime::notification::AlertReach;
    let bus = EventBus::new();
    let SocketFixture { handler, reach, .. } = handler(&bus);
    reach.set_foreground(false);

    handler
        .on_message(&ack_frame(DeviceAppState::Unspecified, true))
        .await
        .unwrap();
    assert!(reach.other_device_attentive());
    handler
        .on_message(&ack_frame(DeviceAppState::Standby, false))
        .await
        .unwrap();
    assert!(reach.other_device_attentive(), "应答上报的不改它");
    handler
        .on_message(&ack_frame(DeviceAppState::Unspecified, false))
        .await
        .unwrap();
    assert!(!reach.other_device_attentive());
}

/// 托管的应答经这条连接的监听器记进可达状态：之后到的帧不再确认。别的状态的应答不算。
#[tokio::test]
async fn the_parking_ack_hands_the_link_over() {
    let bus = EventBus::new();
    let SocketFixture { handler, reach, .. } = handler(&bus);
    reach.begin_parking();

    handler
        .on_message(&device_state_ack(DeviceAppState::Standby))
        .await
        .unwrap();
    assert!(reach.parking_pending());
    assert!(reach.confirms_deliveries());

    handler
        .on_message(&device_state_ack(DeviceAppState::Parking))
        .await
        .unwrap();
    assert!(!reach.parking_pending());
    assert!(!reach.confirms_deliveries(), "应答之后到的帧不确认");
}

fn event_answer(id: &str, refusal: Option<&str>) -> Frame {
    let metadata = refusal
        .map(|reason| {
            std::collections::HashMap::from([
                ("error".to_owned(), b"true".to_vec()),
                ("error_message".to_owned(), reason.as_bytes().to_vec()),
            ])
        })
        .unwrap_or_default();
    flare_im_transport::protocol::frame_with_payload_command(
        builder::ack_message(id.to_owned(), Some(metadata)),
        Reliability::AtLeastOnce,
    )
}

/// The gateway answers an event under its frame id: a bare ACK took it, `error` metadata refused
/// it. A connection that ends leaves what was written on it unanswered.
#[tokio::test]
async fn event_answers_are_matched_by_frame_id() {
    let bus = EventBus::new();
    let SocketFixture {
        handler, answers, ..
    } = handler(&bus);
    let taken = answers.expect("evt-taken");
    let refused = answers.expect("evt-refused");
    let lost = answers.expect("evt-lost");

    handler
        .on_message(&event_answer("evt-refused", Some("not a member")))
        .await
        .unwrap();
    handler
        .on_message(&event_answer("evt-taken", None))
        .await
        .unwrap();
    handler
        .on_message(&event_answer("evt-unknown", None))
        .await
        .unwrap();
    handler
        .on_disconnect(&DisconnectReason::HeartbeatTimeout)
        .await
        .unwrap();

    assert_eq!(taken.await.unwrap(), Ok(()));
    assert_eq!(refused.await.unwrap(), Err("not a member".to_owned()));
    assert!(lost.await.is_err(), "the ended connection answers nothing");
}

/// 被取代的连接迟到的托管应答不算数。
#[tokio::test]
async fn a_parking_ack_from_a_superseded_connection_is_ignored() {
    let bus = EventBus::new();
    let SocketFixture {
        handler,
        epoch,
        reach,
        ..
    } = handler(&bus);
    reach.begin_parking();
    epoch.advance();

    handler
        .on_message(&device_state_ack(DeviceAppState::Parking))
        .await
        .unwrap();
    assert!(reach.parking_pending());
}

/// 连接结束原样（类型化原因 + 连接代数）交给链路状态机，不再在这里按文本猜踢线、令牌过期。
#[tokio::test]
async fn the_end_of_the_current_connection_reaches_the_supervisor_typed() {
    let bus = EventBus::new();
    let SocketFixture {
        handler,
        signals: mut rx,
        ..
    } = handler(&bus);
    let kicked = DisconnectReason::Kicked {
        reason: "DEVICE_CONFLICT".into(),
        ends_session: true,
    };
    handler.on_disconnect(&kicked).await.unwrap();
    match rx.try_recv().expect("the supervisor hears about it") {
        LinkSignal::Lost { epoch, reason } => {
            assert_eq!(epoch, handler.epoch);
            assert_eq!(reason, kicked);
        }
        other => panic!("unexpected signal {other:?}"),
    }
}

/// 换了连接之后，旧连接迟到的断开与帧一律丢弃。
#[tokio::test]
async fn a_superseded_connection_is_ignored() {
    let bus = EventBus::new();
    let SocketFixture {
        handler,
        signals: mut rx,
        epoch,
        dispatcher,
        ..
    } = handler(&bus);
    epoch.advance();
    handler
        .on_disconnect(&DisconnectReason::HeartbeatTimeout)
        .await
        .unwrap();
    assert!(rx.try_recv().is_err(), "旧连接的断开不能让新连接被当成断了");

    let mut stamped = flare_im_transport::protocol::frame_with_payload_command(
        flare_im_transport::protocol::PayloadCommand {
            r#type: PayloadType::Data as i32,
            ..Default::default()
        },
        Reliability::AtLeastOnce,
    );
    stamped.timestamp = crate::runtime::executor::now_millis() - 300_000;
    handler.on_message(&stamped).await.unwrap();
    assert_eq!(
        dispatcher.server_clock().offset_ms(),
        0,
        "旧连接的帧连服务端时钟样本都不算"
    );
}

/// 后台里的 PONG 告诉链路状态机一次后台心跳得到了应答；前台的不报（心跳学习只学后台）。
#[tokio::test]
async fn background_pongs_reach_the_supervisor_as_beats() {
    let bus = EventBus::new();
    let SocketFixture {
        handler,
        signals: mut rx,
        reach,
        ..
    } = handler(&bus);
    let pong = frame_with_system_command(builder::pong(), Reliability::BestEffort);
    handler.on_message(&pong).await.unwrap();
    assert!(rx.try_recv().is_err(), "前台的心跳不报");
    reach.set_foreground(false);
    handler.on_message(&pong).await.unwrap();
    match rx.try_recv().expect("a beat") {
        LinkSignal::Beat { epoch } => assert_eq!(epoch, handler.epoch),
        other => panic!("unexpected signal {other:?}"),
    }
}

/// 服务端打包的载荷帧带着服务端时间戳，是服务端时钟的样本；系统帧不算（本机传输会用本机时钟
/// 合成 PONG），没填时间戳的帧也不算。
#[tokio::test]
async fn payload_frames_sample_the_server_clock() {
    let bus = EventBus::new();
    let SocketFixture {
        handler,
        dispatcher,
        ..
    } = handler(&bus);
    let device_now = crate::runtime::executor::now_millis();
    let mut pong = frame_with_system_command(builder::pong(), Reliability::BestEffort);
    pong.timestamp = device_now + 3_600_000;
    handler.on_message(&pong).await.unwrap();
    assert_eq!(dispatcher.server_clock().offset_ms(), 0);

    let mut unstamped = flare_im_transport::protocol::frame_with_payload_command(
        flare_im_transport::protocol::PayloadCommand {
            r#type: PayloadType::Data as i32,
            ..Default::default()
        },
        Reliability::AtLeastOnce,
    );
    unstamped.timestamp = 0;
    handler.on_message(&unstamped).await.unwrap();
    assert_eq!(dispatcher.server_clock().offset_ms(), 0);

    // The server clock is five minutes behind the device.
    let mut stamped = unstamped.clone();
    stamped.timestamp = device_now - 300_000;
    handler.on_message(&stamped).await.unwrap();
    let offset = dispatcher.server_clock().offset_ms();
    assert!(
        (-301_000..=-299_000).contains(&offset),
        "offset {offset} ms from a frame five minutes behind"
    );
}
