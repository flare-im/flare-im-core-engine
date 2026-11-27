//! Capability packets an extension subscribes to by namespace: non-durable wake-ups the
//! server delivers to this user's online connections (`DataPacket.capability`). Core reads
//! nothing in them beyond the routing id and the expiry.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use super::ExtensionRuntime;
use crate::domain::util::is_under_namespace;

/// The attribute carrying the server-clock expiry, as plugin realtime packets use it.
const ATTR_EXPIRES_AT_MS: &str = "expires_at_ms";

/// One downlink capability packet whose `capability_id` is the subscribed namespace or
/// under it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionRealtimePacket {
    /// The namespace the handler subscribed with.
    pub namespace: String,
    pub capability_id: String,
    pub packet_type: String,
    pub version: String,
    pub payload: Vec<u8>,
    pub attributes: HashMap<String, String>,
    pub correlation_id: Option<String>,
}

/// Receives the capability packets of one namespace. Packets are online-only and at most
/// once: a handler treats one as a hint (for example to pull an aggregate) and recovers
/// missed ones through its own sync on reconnect.
#[async_trait]
pub trait RealtimePacketHandler: Send + Sync {
    async fn on_packet(&self, packet: &ExtensionRealtimePacket);
}

/// The handlers every connection's dispatcher routes capability packets to.
#[derive(Clone, Default)]
pub(crate) struct RealtimeHandlers {
    routes: Vec<(String, Arc<dyn RealtimePacketHandler>)>,
    runtime: Option<Arc<ExtensionRuntime>>,
}

impl RealtimeHandlers {
    pub(crate) fn new(
        routes: Vec<(String, Arc<dyn RealtimePacketHandler>)>,
        runtime: Arc<ExtensionRuntime>,
    ) -> Self {
        Self {
            routes,
            runtime: Some(runtime),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }

    /// Whether some handler subscribed to `capability_id`'s namespace; such a packet is the
    /// extension's and never reaches the plugin realtime path.
    pub(crate) fn claims(&self, capability_id: &str) -> bool {
        self.routes
            .iter()
            .any(|(ns, _)| capability_id == ns || is_under_namespace(capability_id, ns))
    }

    /// Hands `packet` to every handler of its namespace whose extension is enabled, unless it
    /// expired at `server_now_ms`. Returns how many handlers took it.
    pub(crate) fn deliver(
        &self,
        packet: flare_proto::common::CapabilityPacket,
        server_now_ms: u64,
    ) -> usize {
        let expired = packet
            .attributes
            .get(ATTR_EXPIRES_AT_MS)
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|expiry| server_now_ms > expiry);
        if expired {
            return 0;
        }
        let mut delivered = 0;
        for (namespace, handler) in &self.routes {
            let id = packet.capability_id.as_str();
            if id != namespace && !is_under_namespace(id, namespace) {
                continue;
            }
            // A disabled extension is not called; its packets are dropped like any wake-up.
            if let Some(runtime) = &self.runtime
                && runtime.projection_grant(namespace).is_err()
            {
                continue;
            }
            let packet = ExtensionRealtimePacket {
                namespace: namespace.clone(),
                capability_id: packet.capability_id.clone(),
                packet_type: packet.packet_type.clone(),
                version: packet.version.clone(),
                payload: packet.payload.clone(),
                attributes: packet.attributes.clone(),
                correlation_id: packet.correlation_id.clone(),
            };
            let handler = handler.clone();
            // Off the socket read loop: a slow handler must not stall the downlink.
            crate::infrastructure::util::spawn_background(async move {
                handler.on_packet(&packet).await;
            });
            delivered += 1;
        }
        delivered
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use flare_proto::common::CapabilityPacket;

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
            vec![(
                "example".into(),
                seen.clone() as Arc<dyn RealtimePacketHandler>,
            )],
            runtime.clone(),
        );
        assert!(handlers.claims("example"));
        assert!(handlers.claims("example.inner"));
        assert!(!handlers.claims("examples"));
        assert!(!handlers.claims("plugin.call"));

        assert_eq!(handlers.deliver(packet("example.inner", Some(100)), 100), 1);
        seen.1.notified().await;
        assert_eq!(
            seen.0.lock().unwrap().as_slice(),
            [("example".to_string(), "aggregate.advanced".to_string())]
        );
        // Expired on the server clock, and packets of other namespaces, go nowhere.
        assert_eq!(handlers.deliver(packet("example", Some(99)), 100), 0);
        assert_eq!(handlers.deliver(packet("other", None), 100), 0);
        // Disabled: skipped until enabled again.
        runtime
            .set_projection_enabled("example", false)
            .await
            .unwrap();
        assert_eq!(handlers.deliver(packet("example", None), 100), 0);
        runtime
            .set_projection_enabled("example", true)
            .await
            .unwrap();
        assert_eq!(handlers.deliver(packet("example", None), 100), 1);
    }
}
