//! 推送的用例入参与结果：平台推送模块经绑定层传进来的令牌、权限、远程推送与点击载荷。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::notification::NotificationPresentation;

#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushTokenInput {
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

impl std::fmt::Debug for PushTokenInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushTokenInput")
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClearPushTokenRequest {
    /// Provider whose current desired OS token is invalidated.
    pub provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetPushPermissionRequest {
    /// Current OS permission, including explicit denial or revocation.
    pub allowed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PushLifecycleStatus {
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
#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandleRemoteMessageRequest {
    /// Push channel that delivered the message.
    pub provider: String,
    /// The push payload flattened to strings (snake_case keys): uid, tenant_id, conversation_id,
    /// message_id, seq, collapse_id, thread_id, disposition, alert_class, count, badge, title,
    /// body, sound. Keys the engine does not know are ignored.
    pub payload: BTreeMap<String, String>,
    /// Background execution time the platform holds for this push, in milliseconds. Above zero
    /// the engine also wakes the link for one incremental sync within it; the answer never waits
    /// for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_ms: Option<u32>,
}

impl std::fmt::Debug for HandleRemoteMessageRequest {
    // 载荷里有消息预览：只打印键。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandleRemoteMessageRequest")
            .field("provider", &self.provider)
            .field("payload_keys", &self.payload.keys().collect::<Vec<_>>())
            .field("budget_ms", &self.budget_ms)
            .finish()
    }
}

/// How the platform should show one remote push.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RemoteMessageOutcome {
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
#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveNotificationTapRequest {
    /// The push payload flattened to strings, as in handleRemoteMessage.
    pub payload: BTreeMap<String, String>,
}

impl std::fmt::Debug for ResolveNotificationTapRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolveNotificationTapRequest")
            .field("payload_keys", &self.payload.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Where a tapped notification leads; every field is absent when the payload is not for the
/// current account.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationTapResult {
    /// Conversation to open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// Message to scroll to, when the payload named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// Conversation seq of that message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}
