//! 设置页上的「提醒」三组（勿扰、通知预览、多设备）：存着的用户级通知设置与页面显示的值互转，
//! 以及从存着的设置到页面新值要发的那次部分更新。各端不再各写一份映射与比对。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::notification::{
    MultiDeviceAlertPolicy, NotificationPreview, QuietHours, UpdateUserNotificationSettingsRequest,
    UserNotificationSettings,
};

/// 勿扰一组显示的值：关着时也带着时间，再打开时从这份时间开始。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AlertQuietHours {
    pub enabled: bool,
    pub start_minute: u32,
    pub end_minute: u32,
    pub weekdays: u32,
    pub allow_mentions: bool,
}

impl Default for AlertQuietHours {
    /// 关着，22:00 到 08:00，每天，@我 照常提醒。
    fn default() -> Self {
        Self {
            enabled: false,
            start_minute: 22 * 60,
            end_minute: 8 * 60,
            weekdays: 0,
            allow_mentions: true,
        }
    }
}

/// 设置页「提醒」三组显示的值。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationAlertPreferences {
    pub quiet_hours: AlertQuietHours,
    pub preview: NotificationPreview,
    pub multi_device: MultiDeviceAlertPolicy,
}

/// `notification.change_alert_preferences` 的答复：这次改动落定后页面该显示的值。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationAlertSaveResult {
    /// 保存后存着的值；保存失败时是重新读到的服务端的值。
    pub value: NotificationAlertPreferences,
    /// 这一轮保存里有一次被拒或失败（别的设备先改了也算），页面提示「没保存上」。
    pub save_failed: bool,
    /// 之后又改了一次：这个答复不用管，以最后一次改动的答复为准。
    pub superseded: bool,
}

/// 存着的设置显示成什么：没有勿扰时段时开关关着，时间沿用 `shown` 里那一份（没有时用默认）。
pub fn alert_preferences_of(
    settings: &UserNotificationSettings,
    shown: Option<&NotificationAlertPreferences>,
) -> NotificationAlertPreferences {
    let quiet_hours = match settings.quiet_hours {
        Some(stored) => AlertQuietHours {
            enabled: true,
            start_minute: stored.start_minute,
            end_minute: stored.end_minute,
            weekdays: stored.weekdays,
            allow_mentions: stored.allow_mentions,
        },
        None => AlertQuietHours {
            enabled: false,
            ..shown.map(|shown| shown.quiet_hours).unwrap_or_default()
        },
    };
    NotificationAlertPreferences {
        quiet_hours,
        preview: settings.preview,
        multi_device: settings.multi_device,
    }
}

/// 从存着的 `stored` 到页面上的 `next` 要发的更新，基于 `stored` 的版本；什么都没变时为 `None`。
/// 只带变了的项：勿扰关掉是清除，打开或改了时间是整份替换。
pub fn alert_update_of(
    stored: &UserNotificationSettings,
    next: &NotificationAlertPreferences,
) -> Option<UpdateUserNotificationSettingsRequest> {
    let current = alert_preferences_of(stored, Some(next));
    let mut request = UpdateUserNotificationSettingsRequest {
        base_settings_version: stored.settings_version,
        ..Default::default()
    };
    let wanted = next.quiet_hours;
    if wanted.enabled {
        if current.quiet_hours != wanted {
            request.quiet_hours = Some(QuietHours {
                start_minute: wanted.start_minute,
                end_minute: wanted.end_minute,
                weekdays: wanted.weekdays,
                allow_mentions: wanted.allow_mentions,
            });
        }
    } else if current.quiet_hours.enabled {
        request.clear_quiet_hours = true;
    }
    if next.preview != current.preview {
        request.preview = Some(next.preview);
    }
    if next.multi_device != current.multi_device {
        request.multi_device = Some(next.multi_device);
    }
    request.changes_something().then_some(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(quiet_hours: Option<QuietHours>) -> UserNotificationSettings {
        UserNotificationSettings {
            quiet_hours,
            settings_version: 7,
            ..Default::default()
        }
    }

    #[test]
    fn quiet_hours_turned_off_keep_the_times_shown() {
        let mut shown = NotificationAlertPreferences::default();
        shown.quiet_hours.start_minute = 60;
        let value = alert_preferences_of(&stored(None), Some(&shown));
        assert!(!value.quiet_hours.enabled);
        assert_eq!(value.quiet_hours.start_minute, 60);
    }

    #[test]
    fn the_update_carries_only_what_changed_on_the_stored_version() {
        let base = stored(Some(QuietHours {
            start_minute: 1320,
            end_minute: 480,
            weekdays: 0,
            allow_mentions: true,
        }));
        let mut next = alert_preferences_of(&base, None);
        assert_eq!(alert_update_of(&base, &next), None);
        next.preview = NotificationPreview::Hidden;
        let update = alert_update_of(&base, &next).expect("preview changed");
        assert_eq!(update.base_settings_version, 7);
        assert_eq!(update.preview, Some(NotificationPreview::Hidden));
        assert!(update.quiet_hours.is_none() && !update.clear_quiet_hours);
        next.quiet_hours.enabled = false;
        assert!(alert_update_of(&base, &next).unwrap().clear_quiet_hours);
    }
}
