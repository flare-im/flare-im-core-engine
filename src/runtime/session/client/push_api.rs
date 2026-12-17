use super::{ClientRuntime, IMClientInner};
use crate::error::Result;
use crate::runtime::notification::push::inbox::{
    HandleRemoteMessageRequest, InboxSession, NotificationTapResult, RemoteMessageOutcome,
    ResolveNotificationTapRequest,
};
use crate::runtime::notification::push::lifecycle::{PushLifecycleStatus, PushTokenInput};
impl ClientRuntime {
    /// 远程推送的无界面入口：平台推送包收到推送（APNs、FCM、个推）时调用，150 ms 内答复该怎么展示，
    /// 不等网络。按合并键与 seq 去重（链路上已经提示过的不再响），本地已读覆盖了的改为清除；
    /// `budgetMs` 大于零时顺带唤醒链路做一次增量同步，答复不等它。
    pub(crate) async fn process_remote_notification(
        &self,
        request: HandleRemoteMessageRequest,
    ) -> Result<RemoteMessageOutcome> {
        self.device
            .notification_host
            .note_remote_push(crate::runtime::executor::now_millis());
        self.device
            .push_inbox
            .handle(request, self.is_app_foreground_snapshot())
            .await
    }

    /// 点开的通知去哪个会话、哪条消息；载荷不是当前账号的时候什么都不给。
    pub(crate) fn locate_notification_tap(
        &self,
        request: ResolveNotificationTapRequest,
    ) -> Result<NotificationTapResult> {
        self.device.push_inbox.resolve_tap(&request)
    }

    /// 把这一代会话的事实交给推送入口：用户、应用、本地会话库、提示台账与链路。登录准备好、建连
    /// 开始时各调一次（用户、应用、引擎都可能刚换）；登出、断开时由 `clear_session_snapshot` 卸下。
    pub(super) fn attach_push_inbox(&self, g: &IMClientInner) {
        let (Some(user_id), Some(engine)) = (
            g.current_user_id
                .as_ref()
                .filter(|user_id| !user_id.trim().is_empty()),
            g.engine.as_ref(),
        ) else {
            self.device.push_inbox.detach();
            return;
        };
        let app_id = Self::resolve_app_id(g);
        // 链路确认的消息要按应用算合并键，才能和推送落在同一处。
        engine.alert_ledger().scope(&app_id);
        // 通知快照按这个账号写到宿主给的目录（目录跨登录保留，在客户端那份宿主事实里）。
        let notify = engine.notify_center();
        notify.adopt_host(self.device.notification_host.clone());
        notify.bind_settings_scope(&app_id, user_id);
        notify.attach_session(user_id, &app_id);
        // 到达回执的队列在数据根下，只记、只报这个账号的。
        self.device
            .push_inbox
            .receipts()
            .set_owner(user_id, &app_id);
        self.device.push_inbox.attach(InboxSession {
            user_id: user_id.clone(),
            app_id,
            conversations: engine.stores().conversations.clone(),
            alerts: engine.alert_ledger().clone(),
            notify: notify.clone(),
            link: engine.link().clone(),
        });
    }

    pub(super) async fn restore_push_receipts(&self, g: &IMClientInner) {
        if let Some(root) = g.data_root.clone() {
            self.device.push_inbox.receipts().set_root(root).await;
        }
    }
    pub(super) async fn configure_push_transport(&self) {
        use crate::infrastructure::transport::http::{HttpClient, HttpRequestContext};
        use crate::runtime::assembler::account_config::merge_sdk_config_onto;
        let configured = {
            let g = self.device.inner.read().await;
            let base = g.configured_config.clone().unwrap_or_default();
            let config = merge_sdk_config_onto(base, g.sdk_config.as_ref());
            match (
                g.connection.clone(),
                config.device_id.clone(),
                g.data_root.clone(),
            ) {
                (Some(access), Some(device), Some(root))
                    if access.endpoints.is_some() && !device.is_empty() =>
                {
                    // 推送撤销走 Core API，与其它 REST 一样按接入点路由；不带任何会话凭据。
                    let router = access.http_router(
                        crate::infrastructure::transport::http::router::CoreHttpService::CoreApi,
                    );
                    let context = std::sync::Arc::new(HttpRequestContext::new());
                    #[cfg(not(target_arch = "wasm32"))]
                    let http = HttpClient::routed(router, context, config.core_tls_config());
                    #[cfg(target_arch = "wasm32")]
                    let http = HttpClient::routed(router, context);
                    Some((http, root, device))
                }
                _ => None,
            }
        };
        if let Some((http, root, device)) = configured {
            // No bearer is required or retained for pending revocation recovery.
            if self
                .device
                .push_lifecycle
                .configure(http, root, &device)
                .await
                .is_err()
            {
                tracing::warn!("push recovery storage unavailable; existing intent retained");
            }
        }
    }
    /// OS callback, not an IM credential. May arrive before login; permission defaults false.
    pub(crate) async fn install_push_token(
        &self,
        input: PushTokenInput,
    ) -> Result<PushLifecycleStatus> {
        let app_version = input.app_version.clone();
        self.device.push_lifecycle.update(input)?;
        // 到达回执按最近一次登记的应用版本报。
        self.device
            .push_inbox
            .receipts()
            .set_app_version(app_version);
        self.reconcile_push_registration().await
    }
    pub(crate) async fn remove_push_token(&self, provider: &str) -> Result<PushLifecycleStatus> {
        self.device.push_lifecycle.clear(provider)?;
        self.reconcile_push_registration().await
    }
    pub(crate) async fn update_push_permission(
        &self,
        allowed: bool,
    ) -> Result<PushLifecycleStatus> {
        self.device.push_lifecycle.permission(allowed);
        self.reconcile_push_registration().await
    }
    pub(crate) fn read_push_status(&self) -> PushLifecycleStatus {
        self.device.push_lifecycle.status()
    }
    /// Explicit retry/read-back on foreground/network recovery; never blindly replays PUT.
    pub(crate) async fn reconcile_push_registration(&self) -> Result<PushLifecycleStatus> {
        self.configure_push_transport().await;
        let status = self.device.push_lifecycle.reconcile().await;
        self.refresh_push_reach();
        Ok(status)
    }

    /// 推送此刻能不能提示这台设备，写进触达事实。
    pub(super) fn refresh_push_reach(&self) {
        let push = &self.device.push_lifecycle;
        self.device
            .reach_facts
            .set_push(push.notifications_allowed(), push.push_ready());
    }
    pub(super) async fn attach_push_session(&self, generation: u64) {
        let capture = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return;
            }
            self.device.push_lifecycle.detach();
            let stable_device = g
                .sdk_config
                .as_ref()
                .and_then(|v| v.device_id.as_deref())
                .or_else(|| {
                    g.configured_config
                        .as_ref()
                        .and_then(|v| v.device_id.as_deref())
                })
                .filter(|v| !v.is_empty());
            match (
                g.apis.as_ref().map(|apis| &apis.presence_api),
                &g.current_user_id,
                &g.connect_token,
                &g.data_root,
            ) {
                (Some(api), Some(user), Some(token), Some(root))
                    if stable_device == Some(api.push_device_id().as_str()) =>
                {
                    #[cfg(not(target_arch = "wasm32"))]
                    self.device.push_inbox.receipts().attach(
                        crate::runtime::notification::push::receipts::ReceiptSender {
                            device_id: api.push_device_id(),
                            http: api.push_http(),
                            user_id: user.clone(),
                            app_id: Self::resolve_app_id(&g),
                            epoch: generation,
                            generation: self.device.session_generation_snapshot.clone(),
                        },
                    );
                    Some((
                        user.clone(),
                        Self::resolve_app_id(&g),
                        api.push_device_id(),
                        api.push_http(),
                        token.clone(),
                        root.clone(),
                        g.engine
                            .as_ref()
                            .map(|engine| engine.server_clock().clone())
                            .unwrap_or_default(),
                    ))
                }
                _ => None,
            }
        };
        if let Some((user, app, device, http, token, root, server_clock)) = capture {
            // 到达回执用同一个设备报，凭据每批从会话共用的请求上下文现取（刷新、续期之后的那枚），
            // 只在这一代会话还在时用，不会借用下一个账号的。浏览器没有系统推送，也就没有回执。
            #[cfg(not(target_arch = "wasm32"))]
            self.sync_push_receipts_in_background(generation);
            if self
                .device
                .push_lifecycle
                .attach(
                    crate::runtime::notification::push::lifecycle::AttachPushSession {
                        epoch: generation,
                        generation: self.device.session_generation_snapshot.clone(),
                        user,
                        app,
                        device,
                        http,
                        token,
                        root,
                        server_clock,
                    },
                )
                .await
                .is_err()
            {
                tracing::warn!(
                    "push lifecycle session or storage unavailable; no binding dispatched"
                );
                self.reconcile_push_in_background();
                return;
            }
            self.reconcile_push_in_background();
        }
    }
    /// 读进通知扩展记下的回执，再把排着的回执报上去（会话装上、回到前台时）。不挡调用方。
    pub(super) fn sync_push_receipts_in_background(&self, generation: u64) {
        let weak = self.downgrade();
        super::spawn_im_background(async move {
            if let Some(client) = weak.upgrade() {
                let _ = client
                    .in_session_generation(generation, async {
                        client.sync_push_receipts().await;
                        Ok(())
                    })
                    .await;
            }
        });
    }

    /// 读进通知扩展记下的回执，再用当前会话上报。
    pub(super) async fn sync_push_receipts(&self) {
        let receipts = self.device.push_inbox.receipts().clone();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(directory) = self.device.notification_host.snapshot_directory() {
            receipts.ingest(directory).await;
        }
        receipts.flush().await;
    }

    pub(super) fn reconcile_push_in_background(&self) {
        let weak = self.downgrade();
        super::spawn_im_background(async move {
            if let Some(client) = weak.upgrade() {
                let _ = client.reconcile_push_registration().await;
            }
        });
    }
}
