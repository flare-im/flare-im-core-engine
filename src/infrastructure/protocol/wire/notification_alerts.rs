//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::notification::model::alert::{
    AlertQuietHours, NotificationAlertPreferences, NotificationAlertSaveResult,
};
use crate::domain::notification::{
    MultiDeviceAlertPolicy, NotificationPreview, UserNotificationSettings,
};

/// 勿扰一组显示的值：关着时也带着时间，再打开时从这份时间开始。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "AlertQuietHours", rename_all = "camelCase")]
#[schemars(rename = "AlertQuietHours")]
struct AlertQuietHoursWire {
    pub enabled: bool,
    pub start_minute: u32,
    pub end_minute: u32,
    pub weekdays: u32,
    pub allow_mentions: bool,
}

/// 设置页「提醒」显示的值。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "NotificationAlertPreferences", rename_all = "camelCase")]
#[schemars(rename = "NotificationAlertPreferences")]
struct NotificationAlertPreferencesWire {
    /// Show foreground alerts outside the focused conversation.
    #[schemars(extend("default" = true))]
    pub foreground_alerts: bool,
    /// Allow the system default notification sound.
    #[schemars(extend("default" = true))]
    pub sound: bool,
    /// Allow vibration on devices that support it.
    #[schemars(extend("default" = true))]
    pub vibration: bool,
    pub quiet_hours: AlertQuietHours,
    pub preview: NotificationPreview,
    pub multi_device: MultiDeviceAlertPolicy,
}

/// `notification.change_alert_preferences` 的答复：这次改动落定后页面该显示的值。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "NotificationAlertSaveResult", rename_all = "camelCase")]
#[schemars(rename = "NotificationAlertSaveResult")]
struct NotificationAlertSaveResultWire {
    /// 保存后存着的值；保存失败时是重新读到的服务端的值。
    pub value: NotificationAlertPreferences,
    /// 这一轮保存里有一次被拒或失败（别的设备先改了也算），页面提示「没保存上」。
    pub save_failed: bool,
    /// 之后又改了一次：这个答复不用管，以最后一次改动的答复为准。
    pub superseded: bool,
}

model_wire!(AlertQuietHours, AlertQuietHoursWire);
model_wire!(
    NotificationAlertPreferences,
    NotificationAlertPreferencesWire
);
model_wire!(NotificationAlertSaveResult, NotificationAlertSaveResultWire);
