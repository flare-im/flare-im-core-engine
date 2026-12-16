//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::notification::NotificationPresentation;
use crate::domain::notification::model::push::{
    ClearPushTokenRequest, HandleRemoteMessageRequest, NotificationTapResult, PushLifecycleStatus,
    PushTokenInput, RemoteMessageOutcome, ResolveNotificationTapRequest, SetPushPermissionRequest,
};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "PushTokenInput",
    rename_all = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "PushTokenInput")]
struct PushTokenInputWire {
    /// OS delivery provider, such as fcm, apns, getui or jpush.
    pub provider: String,
    /// Native platform: android, ios or harmony.
    pub platform: String,
    /// OS-issued token. Never log or persist outside protected native storage.
    pub token: String,
    /// iOS bundle id or Android applicationId. The server sends APNs to this topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_bundle: Option<String>,
    /// APNs environment for direct APNs or iOS JPush: sandbox or production.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// BCP 47 language tag the server renders notification text in, e.g. zh-CN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    /// IANA time zone, e.g. Asia/Shanghai.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// App version string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    /// What the app can do with a push: dataMessages (Android FCM data messages) and
    /// serviceExtension (iOS notification service extension). Unknown values are rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "ClearPushTokenRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "ClearPushTokenRequest")]
struct ClearPushTokenRequestWire {
    /// Provider whose current desired OS token is invalidated.
    pub provider: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "SetPushPermissionRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "SetPushPermissionRequest")]
struct SetPushPermissionRequestWire {
    /// Current OS permission, including explicit denial or revocation.
    pub allowed: bool,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "PushLifecycleStatus", rename_all = "camelCase")]
#[schemars(rename = "PushLifecycleStatus")]
struct PushLifecycleStatusWire {
    /// disabled, waitingForSession, waitingForToken, pending or registered.
    pub state: String,
    /// Number of OS providers configured in memory.
    pub configured_providers: u32,
    /// Providers confirmed for the current session, not vendor delivery.
    pub registered_providers: u32,
    /// Unresolved revoke intents, including writes with an unknown result.
    pub pending_revocations: u32,
    /// Fixed safe error category; no token, URL, bearer or driver detail.
    pub last_error: Option<String>,
}

/// One remote push the platform push module received.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "HandleRemoteMessageRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "HandleRemoteMessageRequest")]
struct HandleRemoteMessageRequestWire {
    /// Push channel that delivered the message.
    pub provider: String,
    /// The push payload flattened to strings (snake_case keys): uid, app_id, conversation_id,
    /// message_id, seq, collapse_id, thread_id, disposition, alert_class, count, badge, title,
    /// body, sound, vibrate, route. Keys the engine does not know are ignored.
    pub payload: BTreeMap<String, String>,
    /// Background execution time the platform holds for this push, in milliseconds. Above zero
    /// the engine also wakes the link for one incremental sync within it; the answer never waits
    /// for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_ms: Option<u32>,
}

/// How the platform should show one remote push.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "RemoteMessageOutcome", rename_all = "camelCase")]
#[schemars(rename = "RemoteMessageOutcome")]
struct RemoteMessageOutcomeWire {
    /// present (a new notification, may sound), update (silently replace the notification with
    /// the same collapse id), clear (remove the notifications in clearCollapseIds), badgeOnly
    /// (only set the badge) or ignore.
    pub action: String,
    /// What to show, for present and update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<NotificationPresentation>,
    /// Collapse ids of the notifications to remove, for clear.
    #[serde(default)]
    pub clear_collapse_ids: Vec<String>,
    /// Absolute app badge, when the payload carried one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<u32>,
    /// Why the push is ignored (diagnostic): otherAccount, notLoggedIn, stale, alreadyAlerted or
    /// malformed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The payload of a notification the user tapped.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "ResolveNotificationTapRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "ResolveNotificationTapRequest")]
struct ResolveNotificationTapRequestWire {
    /// The push payload flattened to strings, as in handleRemoteMessage.
    pub payload: BTreeMap<String, String>,
}

/// Where a tapped notification leads; every field is absent when the payload is not for the
/// current account.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "NotificationTapResult", rename_all = "camelCase")]
#[schemars(rename = "NotificationTapResult")]
struct NotificationTapResultWire {
    /// Conversation to open; absent for a personal notice from the user's inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// Message to scroll to, when the payload named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// Conversation seq of that message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// Where the business wants the tap to lead (the payload's route); opaque to the engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

model_wire!(PushTokenInput, PushTokenInputWire);
model_wire!(ClearPushTokenRequest, ClearPushTokenRequestWire);
model_wire!(SetPushPermissionRequest, SetPushPermissionRequestWire);
model_wire!(PushLifecycleStatus, PushLifecycleStatusWire);
model_wire!(HandleRemoteMessageRequest, HandleRemoteMessageRequestWire);
model_wire!(RemoteMessageOutcome, RemoteMessageOutcomeWire);
model_wire!(
    ResolveNotificationTapRequest,
    ResolveNotificationTapRequestWire
);
model_wire!(NotificationTapResult, NotificationTapResultWire);
