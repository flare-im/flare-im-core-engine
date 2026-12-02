//! NotifyCenter 手上的用户级通知设置：上线时读、本机改、别的设备改了收到信号再读；会话级的
//! 「全部消息通知」随信号写进本地会话。

use super::*;
use crate::domain::timeline::model::{ReadResult, TimelineFreshness};

impl NotifyCenter {
    // ---------------------------------------------------------------------------------------
    // 用户级通知设置
    // ---------------------------------------------------------------------------------------

    /// The notification settings projection belongs to one authenticated account.
    /// Store its versioned value alongside the other durable sync projections.
    pub(crate) fn bind_settings_scope(&self, tenant: &str, user: &str) {
        let key = format!(
            "notification_settings_projection:{}:{tenant}:{user}",
            tenant.len()
        );
        if self.settings_scope.set(key).is_ok() {
            let center = self.me.clone();
            self.tasks.detach(Box::pin(async move {
                if let Some(center) = center.upgrade() {
                    center.restore_settings().await;
                }
            }));
        }
    }

    async fn persisted_settings(&self) -> Result<Option<ReadResult<UserNotificationSettings>>> {
        let Some(key) = self.settings_scope.get() else {
            return Ok(None);
        };
        self.stores
            .cursors
            .get_raw(key)
            .await?
            .map(|payload| {
                serde_json::from_str(&payload).map_err(|_| {
                    CoreSdkError::localized(
                        ErrorCode::DatabaseError,
                        "invalid notification settings projection",
                    )
                })
            })
            .transpose()
    }

    pub(super) async fn restore_settings(&self) -> Option<UserNotificationSettings> {
        let _io = self.settings_io.lock().await;
        if let Some(settings) = self.cached_settings() {
            return Some(settings);
        }
        match self.persisted_settings().await {
            Ok(Some(read)) => Some(self.install_settings(read)),
            Ok(None) => None,
            Err(error) => {
                tracing::debug!(%error, "cannot restore user notification settings");
                None
            }
        }
    }

    pub(super) async fn commit_settings(
        &self,
        value: UserNotificationSettings,
    ) -> UserNotificationSettings {
        let _io = self.settings_io.lock().await;
        let current = self.settings_projection();
        if let Some(current) = &current
            && current.value.settings_version > value.settings_version
        {
            return current.value.clone();
        }
        if self.ended() {
            return value;
        }
        let changed = current
            .as_ref()
            .is_none_or(|current| current.value != value);
        let read = ReadResult {
            freshness: TimelineFreshness {
                local_version: Some(value.settings_version),
                last_synced_at: Some(self.clock.now_ms()),
                first_sync_complete: true,
            },
            value,
        };
        if let Some(key) = self.settings_scope.get()
            && let Ok(payload) = serde_json::to_string(&read)
            && let Err(error) = self.stores.cursors.save_raw(key, &payload).await
        {
            tracing::debug!(%error, "cannot store user notification settings");
        }
        let value = self.install_settings(read);
        if changed && !self.ended() {
            self.bus
                .emit(SdkEvent::Notification(NotificationEvent::SettingsUpdated {
                    settings_version: value.settings_version,
                }));
        }
        value
    }

    /// Read the account's completed projection without waiting for the link.
    pub(crate) async fn settings(&self) -> Result<ReadResult<Option<UserNotificationSettings>>> {
        let projection = match self.settings_projection() {
            Some(read) => Some(read),
            None => {
                let _io = self.settings_io.lock().await;
                match self.settings_projection() {
                    Some(read) => Some(read),
                    None => self.persisted_settings().await?,
                }
            }
        };
        Ok(match projection {
            Some(read) => ReadResult {
                value: Some(read.value),
                freshness: read.freshness,
            },
            None => ReadResult {
                value: None,
                freshness: TimelineFreshness::default(),
            },
        })
    }

    pub(crate) async fn refresh_settings(&self) -> Result<UserNotificationSettings> {
        self.restore_settings().await;
        let settings = self.settings_remote.fetch().await?;
        Ok(self.commit_settings(settings).await)
    }

    /// 部分更新，返回写入后的完整设置。
    pub(crate) async fn update_settings(
        &self,
        request: UpdateUserNotificationSettingsRequest,
    ) -> Result<UserNotificationSettings> {
        if !request.changes_something() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "the update changes nothing",
            ));
        }
        if request.quiet_hours.is_some() && request.clear_quiet_hours {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "quietHours and clearQuietHours cannot be combined",
            ));
        }
        if request
            .quiet_hours
            .is_some_and(|quiet_hours| !quiet_hours.is_valid())
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "quiet hours minutes must be below 1440 and weekdays within 0x7F",
            ));
        }
        self.restore_settings().await;
        let settings = self.settings_remote.update(&request).await?;
        Ok(self.commit_settings(settings).await)
    }

    fn install_settings(
        &self,
        read: ReadResult<UserNotificationSettings>,
    ) -> UserNotificationSettings {
        let value = read.value.clone();
        let previous = self
            .settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .replace(read);
        if previous.as_ref().map(|read| read.value.preview) != Some(value.preview) {
            self.snapshot_changed();
        }
        value
    }

    /// 别的设备改了设置（用户收件箱 `inbox:<用户>` 上的信号）：用户级的去重新读，会话级的「全部消息通知」
    /// 写进本地会话。信号只是提示，内容以读取结果为准。
    pub(crate) fn on_user_settings_changed(&self, changed: UserSettingsChange) {
        let center = self.me.clone();
        let conversation_id = changed.conversation_id.trim().to_owned();
        if conversation_id.is_empty() {
            let known = self
                .cached_settings()
                .map(|settings| settings.settings_version);
            if known.is_some_and(|version| version >= changed.settings_version) {
                return;
            }
            self.tasks.detach(Box::pin(async move {
                if let Some(center) = center.upgrade()
                    && let Err(error) = center.refresh_settings().await
                {
                    tracing::debug!(%error, "re-reading user notification settings failed");
                }
            }));
        } else {
            let value = changed.notify_all;
            self.tasks.detach(Box::pin(async move {
                if let Some(center) = center.upgrade() {
                    center.apply_notify_all(&conversation_id, value).await;
                }
            }));
        }
    }

    pub(super) async fn apply_notify_all(&self, conversation_id: &str, value: bool) {
        let conversation = match self.stores.conversations.get(conversation_id).await {
            Ok(Some(conversation)) => conversation,
            Ok(None) => return,
            Err(error) => {
                tracing::debug!(%error, "reading the conversation for notify_all failed");
                return;
            }
        };
        if notify_all(&conversation) == value {
            return;
        }
        if let Err(error) = self
            .stores
            .conversations
            .set_notify_all(conversation_id, value)
            .await
        {
            tracing::warn!(%error, "saving notify_all failed");
            return;
        }
        self.bus
            .emit(SdkEvent::Conversation(ConversationEvent::Updated {
                conversation_id: conversation_id.to_owned(),
            }));
    }
}
