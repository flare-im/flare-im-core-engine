use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use flare_proto::common::{CapabilityPacket, TenantNotice};
use tokio::sync::RwLock;

use super::super::Dispatcher;
use crate::application::commands::notification::{
    NotificationHandlerRegistry, NotificationInboundPipeline,
};
use crate::application::commands::{EventDeduper, MessageDeduper};
use crate::events::{EventBus, PluginEvent, SdkEvent};
use crate::extension::metrics::MetricsRecorder;
use crate::infrastructure::protocol::DownlinkPayload;
use crate::runtime::TenantNoticePort;
use crate::runtime::executor::now_millis;

#[derive(Default)]
struct Notices(Mutex<Vec<TenantNotice>>);

impl TenantNoticePort for Notices {
    fn notice(&self, notice: TenantNotice) {
        self.0.lock().unwrap().push(notice);
    }
}

fn dispatcher(bus: &EventBus, notices: Arc<Notices>) -> Dispatcher {
    Dispatcher::new(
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
    )
    .with_tenant_notices(Some(notices))
}

fn realtime(payload: &[u8], expires_at_ms: u64) -> DownlinkPayload {
    DownlinkPayload::Capability(CapabilityPacket {
        capability_id: "plugin.call".into(),
        packet_type: "call.snapshot".into(),
        version: "1".into(),
        payload: payload.to_vec(),
        attributes: HashMap::from([
            ("conversation_id".into(), "conv-1".into()),
            ("plugin_id".into(), "plugin.call".into()),
            ("delivery_id".into(), "d-1".into()),
            ("expires_at_ms".into(), expires_at_ms.to_string()),
        ]),
        correlation_id: Some("d-1".into()),
    })
}

#[tokio::test]
async fn capability_packets_become_plugin_events_and_tenant_notices_reach_the_port() {
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let notices = Arc::new(Notices::default());
    let dispatcher = dispatcher(&bus, notices.clone());
    let live = now_millis() + 60_000;

    dispatcher
        .dispatch(realtime(br#"{"callId":"c-1"}"#, live))
        .await
        .unwrap();
    dispatcher
        .dispatch(realtime(br#"{"callId":"c-2"}"#, now_millis() - 1))
        .await
        .unwrap();
    dispatcher.dispatch(realtime(b"[1]", live)).await.unwrap();
    let notice = TenantNotice {
        topic: "flare.plugin.catalog".into(),
        version: 9,
        spread_ms: 3_000,
        tenant_wide: false,
    };
    dispatcher
        .dispatch(DownlinkPayload::TenantNotice(notice.clone()))
        .await
        .unwrap();

    let mut delivered = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            SdkEvent::Plugin(PluginEvent::Realtime(realtime)) => {
                delivered.push(realtime.payload["callId"].clone())
            }
            SdkEvent::Plugin(PluginEvent::CatalogChanged { .. }) => {
                panic!("the dispatcher hands tenant notices to the port, never to the bus")
            }
            _ => {}
        }
    }
    assert_eq!(delivered, vec![serde_json::json!("c-1")]);
    assert_eq!(*notices.0.lock().unwrap(), vec![notice]);
}

struct Wakeups(tokio::sync::mpsc::Sender<String>);

#[async_trait::async_trait]
impl crate::extension::realtime::RealtimePacketHandler for Wakeups {
    async fn on_packet(&self, packet: &crate::extension::realtime::ExtensionRealtimePacket) {
        let _ = self.0.send(packet.packet_type.clone()).await;
    }
}

/// A packet under an extension's subscribed namespace goes to that extension only: it is
/// not a plugin event, needs none of the plugin attributes, and others stay plugin events.
#[tokio::test]
async fn extension_namespaces_take_their_capability_packets() {
    use crate::extension::realtime::{RealtimeHandlers, RealtimeRoute};
    use crate::extension::{ExtensionDescriptor, ExtensionRuntime};

    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let runtime =
        Arc::new(
            ExtensionRuntime::default().with_descriptors(vec![ExtensionDescriptor {
                namespace: "example".into(),
                contract_version: 1,
                partitions: Vec::new(),
            }]),
        );
    let handlers = RealtimeHandlers::new(
        &crate::runtime::executor::PlatformTasks,
        vec![RealtimeRoute {
            namespace: "example".into(),
            owner: "example".into(),
            handler: Arc::new(Wakeups(tx)),
        }],
        runtime,
    );
    let dispatcher = dispatcher(&bus, Arc::new(Notices::default()))
        .with_realtime_handlers(Some(Arc::new(handlers)));
    dispatcher
        .dispatch(DownlinkPayload::Capability(CapabilityPacket {
            capability_id: "example.aggregate".into(),
            packet_type: "aggregate.advanced".into(),
            version: "1".into(),
            payload: br#"{"version":4}"#.to_vec(),
            attributes: HashMap::new(),
            correlation_id: None,
        }))
        .await
        .unwrap();
    dispatcher
        .dispatch(realtime(br#"{"callId":"c-1"}"#, now_millis() + 60_000))
        .await
        .unwrap();
    assert_eq!(rx.recv().await.as_deref(), Some("aggregate.advanced"));
    let mut plugin = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SdkEvent::Plugin(PluginEvent::Realtime(realtime)) = event {
            plugin.push(realtime.plugin_id.clone());
        }
    }
    assert_eq!(plugin, vec!["plugin.call".to_string()]);
}

/// The packet's expiry is the server's clock. A device clock minutes ahead
/// of the server must not drop live packets, and one minutes behind must
/// not keep stale ones; the event hands the expiry over on the device clock.
#[tokio::test]
async fn packet_expiry_is_judged_on_the_server_clock() {
    for ahead_ms in [5 * 60_000_i64, -5 * 60_000] {
        let bus = EventBus::new();
        let mut events = bus.subscribe();
        let clock =
            crate::runtime::link::server_clock::test_support::clock_with_device_ahead_by(ahead_ms);
        let dispatcher =
            dispatcher(&bus, Arc::new(Notices::default())).with_server_clock(clock.clone());
        let server_now = clock.now_millis();
        dispatcher
            .dispatch(realtime(br#"{"callId":"live"}"#, server_now + 30_000))
            .await
            .unwrap();
        dispatcher
            .dispatch(realtime(br#"{"callId":"stale"}"#, server_now - 30_000))
            .await
            .unwrap();
        let mut delivered = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let SdkEvent::Plugin(PluginEvent::Realtime(realtime)) = event {
                let device_expiry = realtime.expires_at_ms as i64;
                let device_now = now_millis() as i64;
                assert!(
                    (device_expiry - device_now - 30_000).abs() < 5_000,
                    "expiry handed over on the device clock (ahead by {ahead_ms} ms)"
                );
                delivered.push(realtime.payload["callId"].clone());
            }
        }
        assert_eq!(
            delivered,
            vec![serde_json::json!("live")],
            "device clock ahead by {ahead_ms} ms"
        );
    }
}
