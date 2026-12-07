//! Capability packets an extension subscribes to by namespace: non-durable wake-ups the
//! server delivers to this user's online connections (`DataPacket.capability`). Core reads
//! nothing in them beyond the routing id and the expiry.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use super::ExtensionRuntime;
use crate::domain::config::model::defaults::is_under_namespace;
use crate::domain::session::port::TaskSpawner;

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

/// A subscription and the installed extension that owns it.
#[derive(Clone)]
pub(crate) struct RealtimeRoute {
    pub(crate) namespace: String,
    pub(crate) owner: String,
    pub(crate) handler: Arc<dyn RealtimePacketHandler>,
}

impl RealtimeRoute {
    fn matches(&self, capability_id: &str) -> bool {
        capability_id == self.namespace || is_under_namespace(capability_id, &self.namespace)
    }
}

/// The handlers every connection's dispatcher routes capability packets to.
#[derive(Clone, Default)]
pub(crate) struct RealtimeHandlers {
    tasks: Option<&'static dyn TaskSpawner>,
    routes: Vec<RealtimeRoute>,
    runtime: Option<Arc<ExtensionRuntime>>,
}

impl RealtimeHandlers {
    pub(crate) fn new(
        tasks: &'static dyn TaskSpawner,
        routes: Vec<RealtimeRoute>,
        runtime: Arc<ExtensionRuntime>,
    ) -> Self {
        Self {
            tasks: Some(tasks),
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
        self.routes.iter().any(|route| route.matches(capability_id))
    }

    /// Hands `packet` to every handler of its namespace whose extension is enabled, unless it
    /// expired at `server_now_ms`. Returns how many handlers took it.
    pub(crate) fn deliver(
        &self,
        packet: flare_im_core_protocol_grpc_types::common::CapabilityPacket,
        server_now_ms: u64,
    ) -> usize {
        let Some(tasks) = self.tasks else { return 0 };
        let expired = packet
            .attributes
            .get(ATTR_EXPIRES_AT_MS)
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|expiry| server_now_ms > expiry);
        if expired {
            return 0;
        }
        let mut delivered = 0;
        for route in &self.routes {
            if !route.matches(&packet.capability_id) {
                continue;
            }
            // A disabled extension is not called; its packets are dropped like any wake-up.
            if let Some(runtime) = &self.runtime
                && runtime.projection_grant(&route.owner).is_err()
            {
                continue;
            }
            let packet = ExtensionRealtimePacket {
                namespace: route.namespace.clone(),
                capability_id: packet.capability_id.clone(),
                packet_type: packet.packet_type.clone(),
                version: packet.version.clone(),
                payload: packet.payload.clone(),
                attributes: packet.attributes.clone(),
                correlation_id: packet.correlation_id.clone(),
            };
            let handler = route.handler.clone();
            // Off the socket read loop: a slow handler must not stall the downlink.
            tasks.detach(Box::pin(async move {
                handler.on_packet(&packet).await;
            }));
            delivered += 1;
        }
        delivered
    }
}

#[cfg(test)]
#[path = "../../tests/unit/extension/realtime/tests.rs"]
mod tests;
