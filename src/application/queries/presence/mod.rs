//! 在线状态的读模型：用户、设备与连接质量。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionQualityDto {
    pub rtt_ms: i64,
    pub packet_loss_rate: f64,
    pub last_measured_at: i64,
    pub network_type: String,
    pub signal_strength: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePresenceDto {
    pub device_id: String,
    pub platform: String,
    pub model: String,
    pub os_version: String,
    pub last_active_time_ms: i64,
    pub priority: i32,
    pub token_version: i64,
    pub connection_quality: Option<ConnectionQualityDto>,
    pub conversation_id: String,
    pub gateway_id: String,
    pub server_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserPresenceDto {
    pub user_id: String,
    pub is_online: bool,
    pub status: String,
    pub last_seen_ms: i64,
    pub devices: Vec<DevicePresenceDto>,
    /// 头像旁显示的状态（[`PresenceDisplay`]）；从没见过这个用户时缺省。读取时由核心投影。
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub display: Option<PresenceDisplay>,
    /// Local projection checkpoint. Gateway payloads cannot set this field.
    #[serde(default, skip_deserializing)]
    pub freshness: PresenceFreshness,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceFreshness {
    /// Revision of the cached presence for this account session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_version: Option<u64>,
    /// Unix time of the last complete snapshot. A realtime hint is partial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<i64>,
    pub first_sync_complete: bool,
}

/// `presence.batch_get` 的结果：每个不同的请求 id 一条，按请求顺序。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchGetUserPresenceResponse {
    pub presences: Vec<UserPresenceDto>,
}

/// 聊天头、头像角标上的在线状态，各端不再自己从 `isOnline`、`status` 推。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PresenceDisplay {
    Online,
    Busy,
    Away,
    Offline,
}

impl PresenceDisplay {
    /// 一个状态串（`online`、`busy`、`away`、`offline`、`invisible`，不分大小写）的显示；
    /// 认不出的为 `None`。
    pub fn from_status(status: &str) -> Option<Self> {
        match status.trim().to_ascii_lowercase().as_str() {
            "online" => Some(Self::Online),
            "busy" => Some(Self::Busy),
            "away" => Some(Self::Away),
            "offline" | "invisible" => Some(Self::Offline),
            _ => None,
        }
    }

    /// 在线用户按 `status` 的显示：忙碌、离开，其余（含自定义状态）为在线。
    fn online_with(status: &str) -> Self {
        match Self::from_status(status) {
            Some(Self::Busy) => Self::Busy,
            Some(Self::Away) => Self::Away,
            _ => Self::Online,
        }
    }

    /// 实时在线提示（`message.presence_changed`）的显示：`offline`、`invisible` 为离线，
    /// 其余同在线用户的规则，与 `presence.get` 的投影一致。
    pub fn of_hint(status: &str) -> Self {
        if Self::from_status(status) == Some(Self::Offline) {
            Self::Offline
        } else {
            Self::online_with(status)
        }
    }

    pub fn of_snapshot(status: &str, online: bool, known: bool) -> Option<Self> {
        if online {
            Some(Self::online_with(status))
        } else {
            known.then_some(Self::Offline)
        }
    }
}

impl UserPresenceDto {
    pub(crate) fn is_known(&self) -> bool {
        self.is_online || self.last_seen_ms > 0 || !self.devices.is_empty()
    }

    /// 带上 [`Self::display`]：在线时按 `status` 分忙碌、离开，其余为在线；不在线但见过
    /// （有最后在线时间或设备）为离线；从没见过为 `None`。
    pub fn projected(mut self) -> Self {
        self.display = PresenceDisplay::of_snapshot(&self.status, self.is_online, self.is_known());
        self
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/queries/presence/mod/tests.rs"]
mod tests;
