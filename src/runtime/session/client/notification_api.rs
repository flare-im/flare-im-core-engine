//! 通知模块的对外入口：正在看的会话、用户级通知设置的读写、后台展示方、与通知扩展共用的目录、
//! 后台刷新。
//!
//! 焦点、后台展示方与共用目录不依赖登录：宿主常在登录前就报，记在客户端这一份，建连时交给引擎。
//! 设置优先读本地快照，联网时通过同步通道刷新。修改由服务端确认。

#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use super::ClientRuntime;
use crate::domain::notification::{
    BackgroundRefreshResult, UpdateUserNotificationSettingsRequest, UserNotificationSettings,
};
use crate::domain::timeline::model::ReadResult;
use crate::error::{CoreSdkError, ErrorCode, Result};

impl ClientRuntime {
    /// 宿主当前在看的会话（`None`：没有打开任何会话）。正在看的聚焦会话来消息保持静默；打开一个会话时
    /// 取消待发尾部刷新并重置其闸门槽位。不等锁、不等网络。
    pub(crate) fn update_notification_focus(&self, conversation_id: Option<String>) {
        self.device.notification_host.set_focus(conversation_id);
        let focus = self.device.notification_host.focus();
        // 拿不到锁（正在登录、登出）时只记在客户端：引擎读的就是这一份。
        if let Ok(g) = self.read_inner()
            && let Some(engine) = g.engine.as_ref()
        {
            engine.note_user_activity();
            engine.notify_center().focus_changed(focus.as_deref());
        }
    }

    /// 用户级通知设置（勿扰时段、预览、多端策略）。上线时读过、别的设备改了会再读；本地没有时返回待同步状态。
    pub(crate) async fn read_notification_settings(
        &self,
    ) -> Result<ReadResult<Option<UserNotificationSettings>>> {
        let center = self
            .with_engine_async(|engine| engine.notify_center().clone())
            .await?;
        center.settings().await
    }

    /// 部分更新用户级通知设置，返回写入后的完整设置；其余在线设备随后收到变更信号。
    pub(crate) async fn save_notification_settings(
        &self,
        request: UpdateUserNotificationSettingsRequest,
    ) -> Result<UserNotificationSettings> {
        let center = self
            .with_engine_async(|engine| engine.notify_center().clone())
            .await?;
        center.update_settings(request).await
    }

    /// 设置页「提醒」三组（勿扰、通知预览、多设备）显示的值；正在保存时答复保存中的值。
    pub(crate) async fn read_notification_alert_preferences(
        &self,
    ) -> Result<ReadResult<Option<crate::domain::notification::NotificationAlertPreferences>>> {
        let center = self
            .with_engine_async(|engine| engine.notify_center().clone())
            .await?;
        center.alert_preferences().await
    }

    /// 页面改了「提醒」的一行：核心先记下新值，同一时间只发一次保存，只带变了的项；失败时重读
    /// 服务端的值退回去。答复是这次改动落定后该显示的值，之后又改了的答复带 `superseded`。
    pub(crate) async fn save_notification_alert_preferences(
        &self,
        next: crate::domain::notification::NotificationAlertPreferences,
    ) -> Result<crate::domain::notification::NotificationAlertSaveResult> {
        let center = self
            .with_engine_async(|engine| engine.notify_center().clone())
            .await?;
        center.change_alert_preferences(next).await
    }

    /// 平台推送包在后台替引擎出本地通知（接上）或不再出（卸下）。接上后手机在后台由引擎确认并提示从
    /// 链路收到的消息；没接上时提示交给服务端推送。登录前报的记在客户端，建连时带上。
    pub(crate) async fn update_background_presenter(&self, attached: bool) -> Result<()> {
        self.device
            .notification_host
            .set_background_presenter(attached);
        let link = {
            let g = self.read_inner_async().await?;
            match g.engine.as_ref() {
                Some(engine) => {
                    engine.set_background_presenter(attached).await;
                    Some(engine.link().clone())
                }
                None => None,
            }
        };
        // 托管平台（iOS）在后台卸下展示方（短后台宽限即将结束）会触发优雅 Park 交接；
        // 在锁外等交接收尾，宿主据此完成交接后再结束系统后台任务。
        if !attached
            && !self.is_app_foreground_snapshot()
            && let Some(link) = link.as_ref()
        {
            link.parking_settled().await;
        }
        Ok(())
    }

    /// 业务给图标角标加的待处理数（不透明 key 的条数，0 为去掉）：并进 `notification.badge` 与设备
    /// 状态上报的角标基线。属于当前登录会话，登出、换账号时清掉；没有会话时报未连接。
    pub(crate) async fn set_badge_contribution(&self, key: &str, count: u32) -> Result<()> {
        use crate::domain::notification::port::BadgeContributions;
        let center = self
            .with_engine_async(|engine| engine.notify_center().clone())
            .await?;
        center.set_badge_contribution(key, count)
    }

    /// 与 iOS 通知扩展共用的目录（App Group 容器）。会话装上期间引擎在这里写通知快照
    /// （`snapshot.json`），并从这里读扩展记下的到达回执（`receipts.log`）；登出时删掉快照。`None`
    /// 不再写，已有的文件不动。登录前就能报，记在客户端，跨登录保留。浏览器里没有通知扩展。
    pub(crate) async fn update_notification_snapshot_directory(
        &self,
        directory: Option<String>,
    ) -> Result<()> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = directory;
            Err(native_only("the notification snapshot needs a native host"))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let directory = match directory
                .as_deref()
                .map(str::trim)
                .filter(|directory| !directory.is_empty())
            {
                Some(directory) => {
                    let path = std::path::PathBuf::from(directory);
                    if !path.is_absolute() {
                        return Err(CoreSdkError::localized(
                            ErrorCode::InvalidParameter,
                            "the snapshot directory must be an absolute path",
                        ));
                    }
                    Some(path)
                }
                None => None,
            };
            let changed = self.device.notification_host.snapshot_directory() != directory;
            self.device
                .notification_host
                .set_snapshot_directory(directory);
            if changed {
                let g = self.read_inner_async().await?;
                if let Some(engine) = g.engine.as_ref() {
                    engine.notify_center().snapshot_directory_changed();
                }
            }
            Ok(())
        }
    }

    /// 平台给的一次后台刷新（iOS BGAppRefreshTask）：把链路拉起来做一次增量同步，再回到原来的做法
    /// （iOS 重新托管、关掉链路）。预算最多 25 秒；预算用完、没有会话、连不上时 `completed` 为假。
    /// 收尾时读进通知扩展记下的到达回执并报上去，没写出的通知快照写出去：进程随时会被挂起。
    pub(crate) async fn refresh_in_background(
        &self,
        budget_ms: u32,
    ) -> Result<BackgroundRefreshResult> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = budget_ms;
            Err(native_only("background refresh needs a native host"))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::runtime::executor::now_millis;
            use crate::runtime::executor::timeout;
            use crate::runtime::link::WakeSource;

            let budget = Duration::from_millis(u64::from(budget_ms.min(BACKGROUND_REFRESH_CAP_MS)));
            let session = {
                let g = self.read_inner_async().await?;
                match (g.current_user_id.as_deref(), g.engine.as_ref()) {
                    (Some(user_id), Some(engine)) if !user_id.trim().is_empty() => {
                        Some((engine.link().clone(), engine.notify_center().clone()))
                    }
                    _ => None,
                }
            };
            let Some((link, notify)) = session else {
                return Ok(BackgroundRefreshResult { completed: false });
            };
            if budget.is_zero() {
                return Ok(BackgroundRefreshResult { completed: false });
            }
            let started = now_millis();
            let completed = link
                .wake_until_ready(WakeSource::BackgroundRefresh, budget)
                .await;
            // 剩下的时间收尾：回执与快照都是给系统挂起之后用的。
            let spent = Duration::from_millis(now_millis().saturating_sub(started));
            let remaining = budget.saturating_sub(spent);
            let _ = timeout(remaining, async {
                self.sync_push_receipts().await;
                notify.flush_snapshot().await;
            })
            .await;
            // 回到原来的做法：iOS 把链路交回推送通道再关掉，保留链路的平台不动。
            link.end_wake().await;
            link.parking_settled().await;
            Ok(BackgroundRefreshResult { completed })
        }
    }
}

/// 后台刷新最多用多久：iOS 给 BGAppRefreshTask 的时间约 30 秒，留出交回推送通道的几秒。
#[cfg(not(target_arch = "wasm32"))]
const BACKGROUND_REFRESH_CAP_MS: u32 = 25_000;

#[cfg(target_arch = "wasm32")]
fn native_only(message: &'static str) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::OperationNotSupported, message)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/runtime/session/client/notification_api_tests.rs"]
mod tests;
