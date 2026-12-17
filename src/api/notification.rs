//! Host notification callbacks and account notification settings.

use super::IMClient;
use crate::domain::notification::model::push::{
    HandleRemoteMessageRequest, NotificationTapResult, PushLifecycleStatus, PushTokenInput,
    RemoteMessageOutcome, ResolveNotificationTapRequest,
};
use crate::domain::notification::{
    BackgroundRefreshResult, UpdateUserNotificationSettingsRequest, UserNotificationSettings,
};
use crate::domain::timeline::model::ReadResult;
use crate::error::Result;

impl IMClient {
    /// 宿主当前在看的会话（`None`：没有打开任何会话）。前台在看的会话来消息不提示；打开一个会话时它的
    /// 应用内横幅从头计数。不等锁、不等网络。
    pub fn set_notification_focus(&self, conversation_id: Option<String>) {
        self.runtime.update_notification_focus(conversation_id)
    }

    /// 用户级通知设置（勿扰时段、预览、多端策略）。上线时读过、别的设备改了会再读；本地没有时返回待同步状态。
    pub async fn notification_settings(
        &self,
    ) -> Result<ReadResult<Option<UserNotificationSettings>>> {
        self.runtime.read_notification_settings().await
    }

    /// 部分更新用户级通知设置，返回写入后的完整设置；其余在线设备随后收到变更信号。
    pub async fn update_notification_settings(
        &self,
        request: UpdateUserNotificationSettingsRequest,
    ) -> Result<UserNotificationSettings> {
        self.runtime.save_notification_settings(request).await
    }

    /// 设置页「提醒」三组（勿扰、通知预览、多设备）显示的值；正在保存时答复保存中的值。
    pub async fn notification_alert_preferences(
        &self,
    ) -> Result<ReadResult<Option<crate::domain::notification::NotificationAlertPreferences>>> {
        self.runtime.read_notification_alert_preferences().await
    }

    /// 页面改了「提醒」的一行：核心先记下新值，同一时间只发一次保存，只带变了的项；失败时重读
    /// 服务端的值退回去。答复是这次改动落定后该显示的值，之后又改了的答复带 `superseded`。
    pub async fn change_notification_alert_preferences(
        &self,
        next: crate::domain::notification::NotificationAlertPreferences,
    ) -> Result<crate::domain::notification::NotificationAlertSaveResult> {
        self.runtime.save_notification_alert_preferences(next).await
    }

    /// 平台推送包在后台替引擎出本地通知（接上）或不再出（卸下）。接上后手机在后台由引擎确认并提示从
    /// 链路收到的消息；没接上时提示交给服务端推送。登录前报的记在客户端，建连时带上。
    pub async fn set_background_presenter(&self, attached: bool) -> Result<()> {
        self.runtime.update_background_presenter(attached).await
    }

    /// 业务给图标角标加的待处理数：`key` 是调用方自己的不透明标识（1 到 128 字节），`count` 为 0 时
    /// 去掉它。引擎把各 key 的条数加到未读总数上，一起出现在 `notification.badge` 与设备状态上报的
    /// 角标基线里。只属于当前登录会话：登出、换账号时清掉；没有会话时报未连接。
    pub async fn set_badge_contribution(&self, key: &str, count: u32) -> Result<()> {
        self.runtime.set_badge_contribution(key, count).await
    }

    /// 与 iOS 通知扩展共用的目录（App Group 容器）。会话装上期间引擎在这里写通知快照
    /// （`snapshot.json`），并从这里读扩展记下的到达回执（`receipts.log`）；登出时删掉快照。`None`
    /// 不再写，已有的文件不动。登录前就能报，记在客户端，跨登录保留。浏览器里没有通知扩展。
    pub async fn set_notification_snapshot_directory(
        &self,
        directory: Option<String>,
    ) -> Result<()> {
        self.runtime
            .update_notification_snapshot_directory(directory)
            .await
    }

    /// 平台给的一次后台刷新（iOS BGAppRefreshTask）：把链路拉起来做一次增量同步，再回到原来的做法
    /// （iOS 重新托管、关掉链路）。预算最多 25 秒；预算用完、没有会话、连不上时 `completed` 为假。
    /// 收尾时读进通知扩展记下的到达回执并报上去，没写出的通知快照写出去：进程随时会被挂起。
    pub async fn background_refresh(&self, budget_ms: u32) -> Result<BackgroundRefreshResult> {
        self.runtime.refresh_in_background(budget_ms).await
    }

    /// 远程推送的无界面入口：平台推送包收到推送（APNs、FCM、个推）时调用，150 ms 内答复该怎么展示，
    /// 不等网络。按合并键与 seq 去重（链路上已经提示过的不再响），本地已读覆盖了的改为清除；
    /// `budgetMs` 大于零时顺带唤醒链路做一次增量同步，答复不等它。
    pub async fn handle_remote_message(
        &self,
        request: HandleRemoteMessageRequest,
    ) -> Result<RemoteMessageOutcome> {
        self.runtime.process_remote_notification(request).await
    }

    /// 点开的通知去哪个会话、哪条消息；载荷不是当前账号的时候什么都不给。
    pub fn resolve_notification_tap(
        &self,
        request: ResolveNotificationTapRequest,
    ) -> Result<NotificationTapResult> {
        self.runtime.locate_notification_tap(request)
    }

    /// OS callback, not an IM credential. May arrive before login; permission defaults false.
    pub async fn update_push_token(&self, input: PushTokenInput) -> Result<PushLifecycleStatus> {
        self.runtime.install_push_token(input).await
    }

    pub async fn clear_push_token(&self, provider: &str) -> Result<PushLifecycleStatus> {
        self.runtime.remove_push_token(provider).await
    }

    pub async fn set_push_permission(&self, allowed: bool) -> Result<PushLifecycleStatus> {
        self.runtime.update_push_permission(allowed).await
    }

    pub fn push_status(&self) -> PushLifecycleStatus {
        self.runtime.read_push_status()
    }

    /// Explicit retry/read-back on foreground/network recovery; never blindly replays PUT.
    pub async fn reconcile_push(&self) -> Result<PushLifecycleStatus> {
        self.runtime.reconcile_push_registration().await
    }
}
