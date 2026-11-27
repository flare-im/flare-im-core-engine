//! 在线状态的读模型：用户、设备与连接质量。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionQualityDto {
    pub rtt_ms: i64,
    pub packet_loss_rate: f64,
    pub last_measured_at: i64,
    pub network_type: String,
    pub signal_strength: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
}

impl UserPresenceDto {
    /// 带上 [`Self::display`]：在线时按 `status` 分忙碌、离开，其余为在线；不在线但见过
    /// （有最后在线时间或设备）为离线；从没见过为 `None`。
    pub fn projected(mut self) -> Self {
        self.display = if self.is_online {
            Some(PresenceDisplay::online_with(&self.status))
        } else if self.last_seen_ms > 0 || !self.devices.is_empty() {
            Some(PresenceDisplay::Offline)
        } else {
            None
        };
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presence(is_online: bool, status: &str, last_seen_ms: i64) -> UserPresenceDto {
        UserPresenceDto {
            user_id: "u".into(),
            is_online,
            status: status.into(),
            last_seen_ms,
            devices: Vec::new(),
            display: None,
        }
        .projected()
    }

    #[test]
    fn hint_display_matches_the_read_projection() {
        assert_eq!(PresenceDisplay::of_hint("Busy"), PresenceDisplay::Busy);
        assert_eq!(PresenceDisplay::of_hint("invisible"), PresenceDisplay::Offline);
        assert_eq!(PresenceDisplay::of_hint("custom"), PresenceDisplay::Online);
    }

    #[test]
    fn display_follows_online_status_and_last_seen() {
        assert_eq!(
            presence(true, "BUSY", 0).display,
            Some(PresenceDisplay::Busy)
        );
        assert_eq!(presence(true, "", 0).display, Some(PresenceDisplay::Online));
        assert_eq!(
            presence(false, "offline", 5).display,
            Some(PresenceDisplay::Offline)
        );
        assert_eq!(presence(false, "offline", 0).display, None);
    }
}
