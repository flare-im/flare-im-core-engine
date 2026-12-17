//! JSON representation at the Core binding boundary.

use serde::{Deserialize, Serialize};

use crate::domain::notification::model::*;

/// One notification to show (or to replace in place).
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "NotificationPresentation", rename_all = "camelCase")]
struct NotificationPresentationWire {
    /// Notification identity: one per conversation (one per notice for the user's inbox). Used as
    /// the iOS notification identifier and the Android notification tag, so a later notification
    /// for the same conversation replaces it.
    pub collapse_id: String,
    /// Grouping key in the notification centre.
    pub thread_id: String,
    /// Conversation the notification belongs to; empty for the digest notification and for a
    /// personal notice from the user's inbox (its route says where a tap leads).
    pub conversation_id: String,
    /// Server id of the newest message it stands for; empty for a catch-up without a loaded
    /// message and for the digest notification.
    pub message_id: String,
    /// Conversation seq of the newest message it stands for; 0 for the digest notification.
    pub seq: u64,
    /// Title, already rendered in the app's language.
    pub title: String,
    /// Body, already rendered in the app's language.
    pub body: String,
    /// Unread messages the notification stands for, at least 1.
    pub count: u32,
    /// Whether to play a sound; a silent replacement never sounds.
    pub sound: bool,
    /// Whether to vibrate. Silent replacements never vibrate.
    pub vibrate: bool,
    /// messages, quiet, mentions or urgent (Android channel flare.<channel>).
    pub channel: String,
    /// system (an OS notification) or inApp (a banner inside the running app).
    pub surface: String,
    /// Where a tap leads, as the business set it (`OfflinePushInfo.payload`); opaque to the
    /// engine. Absent when the notification has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

/// Payload of notification.clear: remove these notifications of the app.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "NotificationClearEvent", rename_all = "camelCase")]
struct NotificationClearEventWire {
    /// Collapse ids of the notifications to remove.
    pub collapse_ids: Vec<String>,
    /// Remove every notification of the app (the session ended); collapseIds is then empty.
    pub all: bool,
}

/// Payload of notification.badge: the app badge as an absolute value.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "NotificationBadgeEvent", rename_all = "camelCase")]
struct NotificationBadgeEventWire {
    /// Unread total, counted like the conversation list (archived conversations do not count,
    /// muted ones only with mentions).
    pub count: u32,
}

/// How much of a message a notification shows.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "NotificationPreview", rename_all = "camelCase")]
enum NotificationPreviewWire {
    /// Sender and content.
    Full,
    /// Only who sent it; the body says that a message arrived.
    SenderOnly,
    /// Neither sender nor content: a generic title and body.
    Hidden,
}

/// What a phone does with an alert while another device of the same user is in use.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "MultiDeviceAlertPolicy", rename_all = "camelCase")]
enum MultiDeviceAlertPolicyWire {
    /// Wait about 15 seconds; reading the conversation elsewhere in that time cancels the alert.
    Delay,
    /// Alert at once, as if no other device were in use.
    Immediate,
    /// Do not alert; only update the badge.
    BadgeOnly,
}

/// Do-not-disturb hours, in the device's local time.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "QuietHours", rename_all = "camelCase", deny_unknown_fields)]
struct QuietHoursWire {
    /// Start, minute of the day (0..1439), inclusive.
    pub start_minute: u32,
    /// End, minute of the day (0..1439), exclusive. Equal to the start: all day. Smaller than the
    /// start: the window crosses midnight.
    pub end_minute: u32,
    /// Days the window starts on: bit0 Monday .. bit6 Sunday; 0 means every day.
    pub weekdays: u32,
    /// Whether messages that mention the user still ring inside the window.
    pub allow_mentions: bool,
}

fn enabled() -> bool {
    true
}

/// The user's notification settings, shared by all of the user's devices.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "UserNotificationSettings", rename_all = "camelCase")]
struct UserNotificationSettingsWire {
    /// Show foreground alerts outside the focused conversation.
    #[serde(default = "enabled")]
    pub foreground_alerts: bool,
    /// Allow the system default notification sound.
    #[serde(default = "enabled")]
    pub sound: bool,
    /// Allow vibration on devices that support it.
    #[serde(default = "enabled")]
    pub vibration: bool,
    /// Do-not-disturb hours; absent when the user has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
    /// How much a notification shows.
    #[serde(default)]
    pub preview: NotificationPreview,
    /// What a phone does while another device of the user is in use.
    #[serde(default)]
    pub multi_device: MultiDeviceAlertPolicy,
    /// Version of the settings; 0 when the user never changed them. Pass it back as
    /// baseSettingsVersion so a concurrent change elsewhere is not overwritten.
    #[serde(default)]
    pub settings_version: u64,
}

/// A partial update of the user's notification settings: items left out keep their value; at
/// least one item must be given.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(
    remote = "UpdateUserNotificationSettingsRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct UpdateUserNotificationSettingsRequestWire {
    /// Enable or disable foreground alerts outside the focused conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_alerts: Option<bool>,
    /// Enable or disable the system default notification sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<bool>,
    /// Enable or disable vibration on devices that support it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vibration: Option<bool>,
    /// New do-not-disturb hours, replacing the old ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
    /// Remove the do-not-disturb hours. Rejected together with quietHours.
    #[serde(default)]
    pub clear_quiet_hours: bool,
    /// New preview mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<NotificationPreview>,
    /// New multi-device policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_device: Option<MultiDeviceAlertPolicy>,
    /// The settingsVersion the change is based on; 0 skips the check. When the stored settings
    /// changed in the meantime the whole update is rejected: read them again and retry.
    #[serde(default)]
    pub base_settings_version: u64,
}

/// The conversation the user is looking at.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(
    remote = "SetNotificationFocusRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct SetNotificationFocusRequestWire {
    /// Conversation on screen; absent when no conversation is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
}

/// Whether the platform presents alerts itself while the app is in the background.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(
    remote = "SetBackgroundPresenterRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct SetBackgroundPresenterRequestWire {
    /// The platform push module posts local notifications for the engine while the app is in
    /// the background.
    pub attached: bool,
}

/// What business code adds to the app icon badge under an opaque key.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(
    remote = "SetBadgeContributionRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct SetBadgeContributionRequestWire {
    /// The caller's own key, 1 to 128 bytes; setting it again replaces its count.
    pub key: String,
    /// Items the key adds to the badge; 0 removes the key.
    pub count: u32,
}

/// Where the engine keeps the notification snapshot an iOS notification service extension reads.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(
    remote = "SetNotificationSnapshotDirectoryRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct SetNotificationSnapshotDirectoryRequestWire {
    /// Directory shared with the extension (the App Group container on iOS). The engine writes
    /// snapshot.json there and reads the extension's receipts.log from it. Absent: stop writing;
    /// files already there are left alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// One background refresh the platform granted the app (iOS BGAppRefreshTask).
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(
    remote = "BackgroundRefreshRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct BackgroundRefreshRequestWire {
    /// Time the platform grants, in milliseconds; the engine uses at most 25000 of it.
    pub budget_ms: u32,
}

/// How a background refresh ended.
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(remote = "BackgroundRefreshResult", rename_all = "camelCase")]
struct BackgroundRefreshResultWire {
    /// The link came up and the incremental sync finished within the budget. False when the
    /// budget ran out or no session could connect.
    pub completed: bool,
}

model_wire!(NotificationPresentation, NotificationPresentationWire);
model_wire!(NotificationClearEvent, NotificationClearEventWire);
model_wire!(NotificationBadgeEvent, NotificationBadgeEventWire);
model_wire!(NotificationPreview, NotificationPreviewWire);
model_wire!(MultiDeviceAlertPolicy, MultiDeviceAlertPolicyWire);
model_wire!(QuietHours, QuietHoursWire);
model_wire!(UserNotificationSettings, UserNotificationSettingsWire);
model_wire!(
    UpdateUserNotificationSettingsRequest,
    UpdateUserNotificationSettingsRequestWire
);
model_wire!(SetNotificationFocusRequest, SetNotificationFocusRequestWire);
model_wire!(
    SetBackgroundPresenterRequest,
    SetBackgroundPresenterRequestWire
);
model_wire!(SetBadgeContributionRequest, SetBadgeContributionRequestWire);
model_wire!(
    SetNotificationSnapshotDirectoryRequest,
    SetNotificationSnapshotDirectoryRequestWire
);
model_wire!(BackgroundRefreshRequest, BackgroundRefreshRequestWire);
model_wire!(BackgroundRefreshResult, BackgroundRefreshResultWire);
