//! Downlink `DataPacket.capability`: plugin realtime packets (the only
//! capability packets Core sends; app notices have their own payload).

use flare_im_core_protocol_grpc_types::common::CapabilityPacket;
use serde_json::Value;

use crate::events::PluginRealtime;

const ATTR_CONVERSATION_ID: &str = "conversation_id";
const ATTR_DELIVERY_ID: &str = "delivery_id";
const ATTR_EXPIRES_AT_MS: &str = "expires_at_ms";

/// Why a capability packet was dropped (logged, never surfaced).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Dropped {
    Expired,
    Malformed(&'static str),
}

/// Reads one downlink capability packet at `now_ms`, the server time estimate
/// (`expires_at_ms` is the server's clock).
pub(super) fn classify(
    packet: CapabilityPacket,
    now_ms: u64,
) -> Result<Box<PluginRealtime>, Dropped> {
    realtime(packet, now_ms).map(Box::new)
}

fn realtime(packet: CapabilityPacket, now_ms: u64) -> Result<PluginRealtime, Dropped> {
    let CapabilityPacket {
        capability_id,
        packet_type,
        payload,
        mut attributes,
        correlation_id,
        ..
    } = packet;
    if capability_id.is_empty() {
        return Err(Dropped::Malformed("plugin id"));
    }
    if packet_type.is_empty() {
        return Err(Dropped::Malformed("packet type"));
    }
    let expires_at_ms = attributes
        .get(ATTR_EXPIRES_AT_MS)
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or(Dropped::Malformed("expires_at_ms"))?;
    if now_ms > expires_at_ms {
        return Err(Dropped::Expired);
    }
    let Ok(Value::Object(payload)) = serde_json::from_slice::<Value>(&payload) else {
        return Err(Dropped::Malformed("payload is not a JSON object"));
    };
    let delivery_id = attributes
        .remove(ATTR_DELIVERY_ID)
        .filter(|id| !id.is_empty())
        .or(correlation_id.filter(|id| !id.is_empty()))
        .ok_or(Dropped::Malformed("delivery id"))?;
    let conversation_id = attributes
        .remove(ATTR_CONVERSATION_ID)
        .filter(|id| !id.is_empty())
        .ok_or(Dropped::Malformed("conversation id"))?;
    Ok(PluginRealtime {
        plugin_id: capability_id,
        packet_type,
        conversation_id,
        payload,
        delivery_id,
        expires_at_ms,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/dispatcher/plugin_packets/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/dispatcher/plugin_packets/dispatch_tests.rs"]
mod dispatch_tests;
