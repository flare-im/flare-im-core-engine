//! Notification contracts provided by extensions and the host platform.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) trait SnapshotFiles: Send + Sync {
    fn write(&self, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()>;
    fn remove(&self, path: &std::path::Path) -> std::io::Result<()>;
}

use std::collections::HashMap;

use async_trait::async_trait;

use crate::domain::IMMessage;
use crate::domain::content::model::message_elem::{Elem, NotificationElem};

/// Session-owned notification presentation for messages arriving on the live link, and for
/// those a catch-up sync brings back while nobody else alerts the user.
#[async_trait]
pub(crate) trait LiveNotificationSink: Send + Sync {
    fn on_user_settings_changed(&self, changed: crate::domain::notification::UserSettingsChange);
    fn live_candidates(&self, messages: &[IMMessage], user_id: &str) -> Vec<IMMessage>;
    async fn present_live(&self, messages: Vec<IMMessage>, user_id: &str);
    fn catch_up_candidates(&self, messages: &[IMMessage], user_id: &str) -> Vec<IMMessage>;
    async fn present_catch_up(&self, messages: Vec<IMMessage>, user_id: &str);
}

/// Delivery intent is explicit: batching alone cannot distinguish live catch-up from history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboundDelivery {
    Live,
    CatchUp,
    HistoryReplay,
}

/// 从 [`IMMessage`] 投影的业务处理视图（无业务语义）。
#[derive(Debug, Clone)]
pub struct InboundNotificationView<'a> {
    pub message: &'a IMMessage,
    pub notification_type: &'a str,
    pub data: &'a HashMap<String, String>,
    pub persistent: bool,
    pub show_in_list: bool,
    pub show_badge: bool,
    pub play_sound: bool,
}

impl<'a> InboundNotificationView<'a> {
    pub fn from_message(message: &'a IMMessage) -> Option<Self> {
        match message.content.as_ref()? {
            Elem::Notification(n) => Some(Self {
                message,
                notification_type: n.notification_type.trim(),
                data: &n.data,
                persistent: n.persistent,
                show_in_list: n.show_in_list,
                show_badge: n.show_badge,
                play_sound: n.play_sound,
            }),
            Elem::System(system) => Some(Self {
                message,
                notification_type: system.event_kind.trim(),
                data: &system.data,
                persistent: true,
                show_in_list: true,
                show_badge: false,
                play_sound: false,
            }),
            _ => None,
        }
    }

    pub fn is_system(&self) -> bool {
        matches!(self.message.content.as_ref(), Some(Elem::System(_)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationHandleResult {
    Handled,
    Ignored,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NotificationDispatchReport {
    pub matched: usize,
    pub handled: usize,
    pub ignored: usize,
}

/// 业务 SDK 实现的 IM 下行 Notification 处理器。
#[async_trait]
pub trait NotificationHandler: Send + Sync {
    fn matches(&self, notification_type: &str) -> bool;

    /// Business extensions may project their canonical type from typed carrier metadata.
    /// The Core SDK does not interpret any product-specific metadata key.
    fn matches_view(&self, notification: &InboundNotificationView<'_>) -> bool {
        self.matches(notification.notification_type)
    }

    async fn handle(&self, notification: &InboundNotificationView<'_>) -> NotificationHandleResult;
}

/// Alert text an extension supplies for one of its notification types. A side left `None`
/// keeps the notification's own title or body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationPreviewText {
    pub title: Option<String>,
    pub body: Option<String>,
}

/// Renders the alert text of the notification types under one namespace
/// (`<namespace>` itself or `<namespace>.*`). Core ships no text of its own for any
/// notification type; without a provider an alert shows the notification's title and body.
pub trait NotificationPreviewProvider: Send + Sync {
    fn namespace(&self) -> &str;

    /// The text for `notification` in `language` (`"zh"` or `"en"`, the app's language), or
    /// `None` to keep the notification's own.
    fn preview(
        &self,
        notification: &NotificationElem,
        language: &str,
    ) -> Option<NotificationPreviewText>;
}

use crate::domain::notification::{
    UpdateUserNotificationSettingsRequest, UserNotificationSettings,
};

#[async_trait::async_trait]
pub(crate) trait NotificationSettingsRemote: Send + Sync {
    /// 读服务端当前的设置。
    async fn fetch(&self) -> crate::error::Result<UserNotificationSettings>;
    /// 部分更新，返回写入后的完整设置。
    async fn update(
        &self,
        request: &UpdateUserNotificationSettingsRequest,
    ) -> crate::error::Result<UserNotificationSettings>;
}

/// 业务给图标角标加的待处理数（不是未读消息的那些）：不透明的 key 对应条数，属于一个登录会话。
/// 由这个会话的提醒中心实现：总数进 `notification.badge`，也进设备状态上报的角标基线。
pub(crate) trait BadgeContributions: Send + Sync {
    /// 记下 `key` 的条数（0 为去掉这个 key）。key 为空或超长、key 数超上限、会话已结束时报错。
    fn set_badge_contribution(&self, key: &str, count: u32) -> crate::error::Result<()>;
}
