use std::sync::Mutex;

use flare_im_core_protocol_grpc_types::common::CapabilityPacket;

use super::*;
use crate::extension::ExtensionDescriptor;

#[derive(Default)]
struct Seen(Mutex<Vec<(String, String)>>, tokio::sync::Notify);

#[async_trait]
impl RealtimePacketHandler for Seen {
    async fn on_packet(&self, packet: &ExtensionRealtimePacket) {
        self.0
            .lock()
            .unwrap()
            .push((packet.namespace.clone(), packet.packet_type.clone()));
        self.1.notify_one();
    }
}

fn packet(id: &str, expires: Option<u64>) -> CapabilityPacket {
    CapabilityPacket {
        capability_id: id.into(),
        packet_type: "aggregate.advanced".into(),
        version: "1".into(),
        payload: br#"{"version":7}"#.to_vec(),
        attributes: expires
            .map(|at| HashMap::from([(ATTR_EXPIRES_AT_MS.to_string(), at.to_string())]))
            .unwrap_or_default(),
        correlation_id: None,
    }
}

fn runtime(namespace: &str) -> Arc<ExtensionRuntime> {
    Arc::new(
        ExtensionRuntime::default().with_descriptors(vec![ExtensionDescriptor {
            namespace: namespace.into(),
            contract_version: 1,
            partitions: Vec::new(),
        }]),
    )
}

#[tokio::test]
async fn packets_reach_the_namespace_handler_until_expired_or_disabled() {
    let seen = Arc::new(Seen::default());
    let runtime = runtime("example");
    let handlers = RealtimeHandlers::new(
        &crate::runtime::executor::PlatformTasks,
        vec![RealtimeRoute {
            namespace: "example.events".into(),
            owner: "example".into(),
            handler: seen.clone(),
        }],
        runtime.clone(),
    );
    assert!(handlers.claims("example.events"));
    assert!(handlers.claims("example.events.inner"));
    assert!(!handlers.claims("example"));
    assert!(!handlers.claims("example.events_other"));
    assert!(!handlers.claims("plugin.call"));

    assert_eq!(
        handlers.deliver(packet("example.events.inner", Some(100)), 100),
        1
    );
    seen.1.notified().await;
    assert_eq!(
        seen.0.lock().unwrap().as_slice(),
        [(
            "example.events".to_string(),
            "aggregate.advanced".to_string()
        )]
    );
    // Expired on the server clock, and packets of other namespaces, go nowhere.
    assert_eq!(handlers.deliver(packet("example.events", Some(99)), 100), 0);
    assert_eq!(handlers.deliver(packet("other", None), 100), 0);
    // Disabled: skipped until enabled again.
    runtime
        .set_projection_enabled("example", false)
        .await
        .unwrap();
    assert_eq!(handlers.deliver(packet("example.events", None), 100), 0);
    runtime
        .set_projection_enabled("example", true)
        .await
        .unwrap();
    assert_eq!(handlers.deliver(packet("example.events", None), 100), 1);
}
