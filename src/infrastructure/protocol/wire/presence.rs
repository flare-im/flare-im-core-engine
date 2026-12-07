//! Presence request and response shapes used by the Core HTTP gateway.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub(crate) fn snapshot_hint(
    user_id: String,
    status: String,
    occurred_at: i64,
) -> flare_im_core_protocol_grpc_types::common::PresenceHintPacket {
    flare_im_core_protocol_grpc_types::common::PresenceHintPacket {
        user_id,
        status,
        occurred_at: Some(occurred_at),
        ..Default::default()
    }
}

/// The API gateway intentionally accepts snake_case for this request body.
#[derive(Debug, Serialize)]
pub(crate) struct BatchGetUserPresenceHttpRequest {
    pub(crate) user_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BatchGetUserPresenceHttpResponse<T> {
    #[serde(default)]
    pub(crate) presences: HashMap<String, T>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WatchUserPresenceHttpRequest<'a> {
    pub(crate) user_ids: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cursor: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WatchUserPresenceHttpResponse<T> {
    pub(crate) cursor: Option<String>,
    #[serde(default)]
    pub(crate) presences: HashMap<String, T>,
}

#[derive(Debug, Serialize)]
pub(crate) struct LogoutPresenceHttpRequest {
    pub(crate) conversation_id: String,
}

/// The gateway returns the online service's logout result in `data`.
#[derive(Debug, Deserialize)]
pub(crate) struct LogoutPresenceHttpResponse {
    #[serde(default)]
    pub(crate) success: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListUserDevicesHttpResponse<T> {
    #[serde(default)]
    pub(crate) devices: Vec<T>,
}

#[derive(Debug, Serialize)]
pub(crate) struct KickDeviceHttpRequest {
    pub(crate) reason: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct KickDeviceHttpResponse {
    #[serde(default)]
    pub(crate) success: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HttpUserPresence {
    pub(crate) user_id: String,
    pub(crate) is_online: bool,
    pub(crate) last_seen: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) devices: Vec<HttpDevicePresence>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HttpDevicePresence {
    pub(crate) device_id: String,
    pub(crate) platform: String,
    pub(crate) model: String,
    pub(crate) os_version: String,
    pub(crate) last_active_time: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) priority: String,
    pub(crate) token_version: String,
    pub(crate) connection_quality: Option<HttpConnectionQuality>,
    pub(crate) conversation_id: String,
    pub(crate) gateway_id: String,
    pub(crate) server_id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HttpConnectionQuality {
    pub(crate) rtt_ms: i64,
    pub(crate) packet_loss_rate: f64,
    pub(crate) last_measured_at: i64,
    pub(crate) network_type: String,
    pub(crate) signal_strength: i32,
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/protocol/wire/presence/tests.rs"]
mod tests;
