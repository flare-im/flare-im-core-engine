//! Presence request and response shapes used by the Core HTTP gateway.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub(crate) fn snapshot_hint(
    user_id: String,
    status: String,
    occurred_at: i64,
) -> flare_proto::common::PresenceHintPacket {
    flare_proto::common::PresenceHintPacket {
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
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchGetUserPresenceHttpResponse<T> {
    pub(crate) presences: HashMap<String, T>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WatchUserPresenceHttpRequest<'a> {
    pub(crate) user_ids: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cursor: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WatchUserPresenceHttpResponse<T> {
    pub(crate) cursor: Option<String>,
    pub(crate) presences: HashMap<String, T>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogoutPresenceHttpRequest {
    pub(crate) conversation_id: String,
}

/// The gateway returns the online service's logout result in `data`.
#[derive(Debug, Deserialize)]
pub(crate) struct LogoutPresenceHttpResponse {
    pub(crate) success: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListUserDevicesHttpResponse<T> {
    pub(crate) devices: Vec<T>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KickDeviceHttpRequest {
    pub(crate) reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KickDeviceHttpResponse {
    pub(crate) success: bool,
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/protocol/wire/presence/tests.rs"]
mod tests;
