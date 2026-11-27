//! Wire ↔ 领域：用户级通知设置与「用户设置变了」信号。

use flare_proto::common::{
    MultiDeviceAlertPolicy as WirePolicy, NotificationPreview as WirePreview,
    QuietHours as WireQuietHours, UserNotificationSettings as WireSettings,
    UserNotificationSettingsSync, UserSettingsChanged,
};
use prost::Message as _;

use crate::domain::notification::{
    MultiDeviceAlertPolicy, NotificationPreview, QuietHours, UpdateUserNotificationSettingsRequest,
    UserNotificationSettings, UserSettingsChange,
};

/// 未指明的预览按完整、未指明的多端策略按延迟（与服务端一致）；
/// 不认识的取值按最保守的一档：预览隐藏、多端延迟。
impl From<&WireSettings> for UserNotificationSettings {
    fn from(settings: &WireSettings) -> Self {
        let preview = match WirePreview::try_from(settings.preview) {
            Ok(WirePreview::Unspecified | WirePreview::Full) => NotificationPreview::Full,
            Ok(WirePreview::SenderOnly) => NotificationPreview::SenderOnly,
            Ok(WirePreview::Hidden) | Err(_) => NotificationPreview::Hidden,
        };
        let multi_device = match WirePolicy::try_from(settings.multi_device) {
            Ok(WirePolicy::Immediate) => MultiDeviceAlertPolicy::Immediate,
            Ok(WirePolicy::BadgeOnly) => MultiDeviceAlertPolicy::BadgeOnly,
            Ok(WirePolicy::Unspecified | WirePolicy::Delay) | Err(_) => {
                MultiDeviceAlertPolicy::Delay
            }
        };
        Self {
            quiet_hours: settings.quiet_hours.as_ref().map(|quiet| QuietHours {
                start_minute: quiet.start_minute,
                end_minute: quiet.end_minute,
                weekdays: quiet.weekdays,
                allow_mentions: quiet.allow_mentions,
            }),
            preview,
            multi_device,
            settings_version: settings.settings_version,
        }
    }
}

/// 服务端回包里的设置；没带时按缺省。
pub(crate) fn settings_of(settings: Option<&WireSettings>) -> UserNotificationSettings {
    settings.map_or_else(
        UserNotificationSettings::default,
        UserNotificationSettings::from,
    )
}

fn preview_to_wire(preview: NotificationPreview) -> WirePreview {
    match preview {
        NotificationPreview::Full => WirePreview::Full,
        NotificationPreview::SenderOnly => WirePreview::SenderOnly,
        NotificationPreview::Hidden => WirePreview::Hidden,
    }
}

fn policy_to_wire(policy: MultiDeviceAlertPolicy) -> WirePolicy {
    match policy {
        MultiDeviceAlertPolicy::Delay => WirePolicy::Delay,
        MultiDeviceAlertPolicy::Immediate => WirePolicy::Immediate,
        MultiDeviceAlertPolicy::BadgeOnly => WirePolicy::BadgeOnly,
    }
}

impl From<&UpdateUserNotificationSettingsRequest> for UserNotificationSettingsSync {
    fn from(request: &UpdateUserNotificationSettingsRequest) -> Self {
        Self {
            quiet_hours: request.quiet_hours.map(|quiet| WireQuietHours {
                start_minute: quiet.start_minute,
                end_minute: quiet.end_minute,
                weekdays: quiet.weekdays,
                allow_mentions: quiet.allow_mentions,
            }),
            clear_quiet_hours: request.clear_quiet_hours,
            preview: request
                .preview
                .map(|preview| preview_to_wire(preview) as i32),
            multi_device: request
                .multi_device
                .map(|policy| policy_to_wire(policy) as i32),
            base_settings_version: request.base_settings_version,
        }
    }
}

/// 解码用户收件箱上的 `UserSettingsChanged` 帧。
pub(crate) fn decode_user_settings_change(
    payload: &[u8],
) -> Result<UserSettingsChange, prost::DecodeError> {
    let changed = UserSettingsChanged::decode(payload)?;
    Ok(UserSettingsChange {
        conversation_id: changed.conversation_id,
        settings_version: changed.settings_version,
        notify_all: changed.notify_all,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 协议里未指明的取值按缺省，不认识的按最保守的一档。
    #[test]
    fn wire_settings_map_onto_the_dto() {
        let wire = WireSettings {
            quiet_hours: None,
            preview: 0,
            multi_device: 0,
            settings_version: 0,
        };
        assert_eq!(
            UserNotificationSettings::from(&wire),
            UserNotificationSettings::default()
        );
        let odd = WireSettings {
            preview: 99,
            multi_device: 99,
            ..wire
        };
        let settings = UserNotificationSettings::from(&odd);
        assert_eq!(settings.preview, NotificationPreview::Hidden);
        assert_eq!(settings.multi_device, MultiDeviceAlertPolicy::Delay);
    }

    /// 部分更新：没带的项在协议里也不带，清除勿扰时段单独一个开关。
    #[test]
    fn an_update_carries_only_what_changes() {
        let request: UpdateUserNotificationSettingsRequest = serde_json::from_value(
            serde_json::json!({"preview": "hidden", "baseSettingsVersion": 4}),
        )
        .unwrap();
        let wire = UserNotificationSettingsSync::from(&request);
        assert_eq!(wire.preview, Some(WirePreview::Hidden as i32));
        assert_eq!(wire.multi_device, None);
        assert_eq!(wire.quiet_hours, None);
        assert!(!wire.clear_quiet_hours);
        assert_eq!(wire.base_settings_version, 4);
    }
}
