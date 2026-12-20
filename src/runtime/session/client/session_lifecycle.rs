use std::sync::Arc;
use std::time::Duration;

use flare_im_transport::HeartbeatAppState;

use crate::CoreSdkError;
use crate::domain::SdkState;
use crate::error::{ErrorCode, Result};
use crate::extension::storage::{LoginDbKind, OpenedAccountStore};
use crate::infrastructure::transport::http::HttpRequestContext;
use crate::runtime::assembler::account_config::{
    merge_sdk_config, resolve_connect_token, resolve_sdk_data_root,
};
use crate::runtime::assembler::{AssemblyOptions, assemble};
use crate::runtime::executor::timeout;
#[cfg(target_arch = "wasm32")]
use crate::runtime::link::ConnectionRuntime;
use crate::runtime::session::AccountSnapshot;

use super::{
    ClientRuntime, IMClientInner, NetworkChangeEvent, SdkConfigOverlay, spawn_im_background,
};

struct PreparedAccount<'a> {
    inner: IMClientInner,
    opening_generation: u64,
    user_id: &'a str,
    preserve_outbox: bool,
    same_user: bool,
    previous_user: Option<String>,
    previous_vault: Option<super::refresh_vault::RefreshTokenVault>,
    applied_network: Option<NetworkChangeEvent>,
}

impl ClientRuntime {
    /// IM 链路是否在线。账号的本地能力是否可用由 [`Self::session_active_sync`] 报告。
    pub async fn is_connected(&self) -> bool {
        matches!(self.state(), SdkState::Ready)
    }

    /// 应用前后台状态（`lifecycle.set_app_state`）。进入后台拉长心跳、同步降配、健康簿落盘；
    /// 回到前台恢复心跳并立即验活当前连接，停在退避里的链路立即重试，同时做一次前台收敛。
    ///
    /// 进后台即托管的平台（iOS）上，进后台的这一次调用等托管交接收尾才返回（交接每一步都有时限，
    /// 合计约 3.5 秒）：平台包据此恰好持有这么久的后台执行。其它平台立即返回。
    pub(crate) async fn update_app_state(&self, state: HeartbeatAppState) -> Result<()> {
        self.store_heartbeat_app_state_snapshot(state);
        let g = self.read_inner_async().await?;
        let generation = g.session_generation;
        let link = match g.engine.as_ref() {
            Some(engine) => {
                engine.set_app_state(state).await?;
                // I9：同步收敛跟随前后台降配（后台批/页减半，让电让带宽）。
                engine
                    .sync_manager()
                    .attention()
                    .set_app_in_background(matches!(state, HeartbeatAppState::Background));
                Some(engine.link().clone())
            }
            None => None,
        };
        drop(g);
        if matches!(state, HeartbeatAppState::Background)
            && let Some(link) = link.as_ref()
        {
            // 在锁外等：交接要几秒，期间登出、查询、推送入口都不能被挡住。
            link.parking_settled().await;
        }
        if matches!(state, HeartbeatAppState::Foreground) {
            self.reconcile_push_in_background();
            // 后台期间通知扩展记下的到达回执读进来报上去。
            self.sync_push_receipts_in_background(generation);
            let weak = self.downgrade();
            spawn_im_background(async move {
                if let Some(client) = weak.upgrade() {
                    let _ = client.sync_foreground_convergence_silent(generation).await;
                }
            });
        }
        Ok(())
    }

    /// 更新 NAT 空闲超时探测结果。传入 `None` 表示清除探测值。
    pub(crate) async fn update_heartbeat_nat_timeout(
        &self,
        timeout: Option<Duration>,
    ) -> Result<()> {
        let g = self.read_inner_async().await?;
        if let Some(engine) = g.engine.as_ref() {
            engine.set_heartbeat_nat_timeout(timeout).await?;
        }
        Ok(())
    }

    /// 当前实际心跳间隔；未连接时返回 `None`。
    pub(crate) async fn link_heartbeat_interval(&self) -> Result<Option<Duration>> {
        let g = self.read_inner_async().await?;
        match g.engine.as_ref() {
            Some(engine) => Ok(engine.heartbeat_effective_interval().await),
            None => Ok(None),
        }
    }

    /// 平台网络状态变化通知（`connection.notify_network_change`）。
    ///
    /// `interface` + `fingerprintHint` 决定网络指纹：健康记录按网络分开（同一接入点 Wi-Fi 下好、某运营商
    /// 蜂窝下差是常态）。不可用时链路挂起、发件箱计时冻结；恢复时对仍在的连接立即验活（旧路径上的连接
    /// 常被中间设备静默丢弃），并按新网络的健康记录决定是否换接入点。怎么恢复由链路状态机决定，
    /// 这里只转告。
    #[tracing::instrument(skip(self, event), fields(available = event.available, interface = event.interface.as_deref().unwrap_or("unknown")))]
    pub(crate) async fn report_network_change(&self, event: NetworkChangeEvent) -> Result<()> {
        // 记下完整输入：登录前的首报（平台之后对相同状态去重）要带进之后新建的运行时与链路。
        let (changed, link) = {
            let mut current = self.device.inner.write().await;
            current.last_network = Some(event.clone());
            let unmetered = event.available
                && event.metered == Some(false)
                && !event.expensive.unwrap_or(false);
            current.plugin_host.bundles.choices.set_unmetered(unmetered);
            let changed = current.connection.as_ref().is_some_and(|access| {
                access.report_network(
                    event.available,
                    event.interface.as_deref(),
                    event.fingerprint_hint.as_deref(),
                )
            });
            let link = current.engine.as_ref().map(|engine| engine.link().clone());
            (changed, link)
        };
        tracing::info!(
            interface = event.interface.as_deref().unwrap_or("unknown"),
            expensive = event.expensive,
            metered = event.metered,
            reason = event.reason.as_deref().unwrap_or("network_change"),
            fingerprint_changed = changed,
            "network change reported"
        );
        if let Some(link) = link {
            link.network_changed(event.available, changed).await;
        }
        if event.available {
            self.reconcile_push_in_background();
        }
        Ok(())
    }

    /// 与 [`Self::state`] / 传输层 `Ready` 不同：未登录时引擎可能仍存在，此时本方法为 `false`。
    pub(crate) fn has_active_session(&self) -> bool {
        self.active_connected_apis_snapshot().is_some()
    }

    /// 返回当前登录用户 ID；未登录时返回 `None`。
    pub(crate) async fn read_current_user_id(&self) -> Option<String> {
        self.device.inner.read().await.current_user_id.clone()
    }

    /// 会话代际：准备或结束账号会话时递增，供 Tauri `SdkState` 判断 API 快照是否过期。
    pub async fn session_generation(&self) -> u64 {
        self.load_session_generation_snapshot()
    }

    /// 同步读取当前会话代际快照，供绑定层命中缓存时避开 async 锁。
    pub fn session_generation_snapshot(&self) -> u64 {
        self.load_session_generation_snapshot()
    }

    /// 主动退出登录并清空 SDK 会话上下文。
    ///
    /// 该操作会断开链路、清除凭据并撤销当前账号的 API 句柄。
    /// 通过 [`Self::login`] 或 [`Self::prepare`] 后接 [`Self::connect`] 开启新会话。
    pub(crate) async fn end_account(&self, generation: u64) -> Result<()> {
        self.logout_session(generation).await.map(|_| ())
    }

    async fn logout_session(&self, expected_generation: u64) -> Result<u64> {
        let (
            engine,
            presence_api,
            presence_user_id,
            http_request_context,
            capability_api,
            generation,
            lifecycle,
        ) = {
            let mut g = self.device.inner.write().await;
            if g.session_generation != expected_generation {
                return Err(Self::not_connected());
            }
            let lifecycle = self.extension_lifecycle_snapshot(&g);
            let apis = g.apis.take();
            let presence_api = apis.as_ref().map(|apis| apis.presence_api.clone());
            let presence_user_id = g.current_user_id.clone();
            let engine = self.retire_account(&mut g);
            // 登出即放弃这个账号的长效凭据：内存里的与宿主安全存储里的都不留。
            if let (Some(vault), Some(user)) =
                (g.refresh_token_vault.take(), presence_user_id.as_deref())
            {
                vault.clear(user).await;
            }
            let capability_api = apis.map(|apis| apis.capability_api);
            let http_request_context = g.http_request_context.clone();
            (
                engine,
                presence_api,
                presence_user_id,
                http_request_context,
                capability_api,
                g.session_generation,
                lifecycle,
            )
        };
        // Open web bundle pages end with the session; what bundles stored goes.
        if let Some(api) = capability_api.as_ref() {
            api.end_bundle_sessions(presence_user_id.as_deref()).await;
        }
        // 登出撤销这台设备的推送绑定；切账号、重连只是脱开会话，绑定留给同一身份的下一个会话。
        self.device.push_lifecycle.sign_out();
        self.reconcile_push_in_background();
        if let Some(engine) = engine.as_ref() {
            engine.deactivate_local_session().await;
        }
        if let (Some(api), Some(user_id)) = (presence_api.as_ref(), presence_user_id.as_deref()) {
            let logout_result = api.logout_user_device_presence(user_id).await;
            if let Err(err) = logout_result {
                tracing::warn!(%err, "active presence logout failed; falling back to transport disconnect");
            }
        }
        if let Some(context) = http_request_context.as_ref() {
            context.set_auth_context(String::new(), None).await;
            context.clear_scoped_context().await;
        }
        if let Some(engine) = &engine
            && engine.link().stop().await
        {
            Self::notify_extension_disconnect_snapshot(&lifecycle).await;
        }
        Self::notify_extension_logout_snapshot(&lifecycle).await;
        if let Some(mut engine) = engine {
            engine.close_account_storage().await;
        }
        Ok(generation)
    }

    fn retire_account(
        &self,
        inner: &mut super::IMClientInner,
    ) -> Option<crate::runtime::SdkEngine> {
        let engine = inner.engine.take();
        if let Some(engine) = &engine {
            engine.retire_local_session();
        }
        inner.current_user_id = None;
        inner.connect_token = None;
        inner.refresh_token = None;
        inner.session_generation = inner.session_generation.wrapping_add(1);
        self.store_session_generation_snapshot(inner.session_generation);
        self.clear_session_snapshot();
        self.store_state_snapshot(SdkState::Disconnected);
        engine
    }

    /// 反初始化 SDK 运行态。
    ///
    /// 与 [`Self::logout`] 的区别：`logout` 只结束当前用户会话并保留 `init` 配置；
    /// `uninit` 会在结束会话后清空环境、配置、数据根与宿主 HTTP 上下文，允许同一 client
    /// 以新的 `SdkConfigOverlay` 重新 [`Self::init`]。
    pub(crate) async fn uninitialize(&self, expected_generation: u64) -> Result<()> {
        let generation = self.logout_session(expected_generation).await?;
        {
            let mut g = self.device.inner.write().await;
            if g.session_generation != generation {
                return Err(Self::not_connected());
            }
            g.environment = None;
            g.sdk_config = None;
            g.data_root = None;
            g.http_request_context = None;
            g.notification_registry = None;
        }
        Ok(())
    }

    /// 登录前清理旧会话：presence / disconnect 带短超时，避免 Consul 或 gRPC 阻塞 `sdk_login`。
    async fn logout_for_login(&self, expected_generation: u64) -> Result<u64> {
        const PRESENCE_LOGOUT_TIMEOUT: Duration = Duration::from_secs(2);
        const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(3);

        let (
            engine,
            presence_api,
            presence_user_id,
            http_request_context,
            capability_api,
            generation,
            lifecycle,
        ) = {
            let mut g = self.device.inner.write().await;
            if g.session_generation != expected_generation {
                return Err(Self::not_connected());
            }
            let lifecycle = self.extension_lifecycle_snapshot(&g);
            let apis = g.apis.take();
            let presence_api = apis.as_ref().map(|apis| apis.presence_api.clone());
            let presence_user_id = g.current_user_id.clone();
            let capability_api = apis.map(|apis| apis.capability_api);
            let engine = self.retire_account(&mut g);
            let http_request_context = g.http_request_context.clone();
            (
                engine,
                presence_api,
                presence_user_id,
                http_request_context,
                capability_api,
                g.session_generation,
                lifecycle,
            )
        };
        // A new sign-in ends the open bundle pages; what bundles stored stays.
        if let Some(api) = capability_api.as_ref() {
            api.end_bundle_sessions(None).await;
        }
        self.reconcile_push_in_background();
        if let Some(engine) = engine.as_ref() {
            engine.deactivate_local_session().await;
        }

        if let (Some(api), Some(user_id)) = (presence_api.as_ref(), presence_user_id.as_deref()) {
            let logout_future = api.logout_user_device_presence(user_id);
            match timeout(PRESENCE_LOGOUT_TIMEOUT, logout_future).await {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    tracing::warn!(%err, "presence logout before login failed");
                }
                Err(_) => tracing::warn!("presence logout before login timed out"),
            }
        }
        if let Some(context) = http_request_context.as_ref() {
            context.set_auth_context(String::new(), None).await;
            context.clear_scoped_context().await;
        }
        if let Some(engine) = &engine {
            match timeout(DISCONNECT_TIMEOUT, engine.link().stop()).await {
                Ok(true) => Self::notify_extension_disconnect_snapshot(&lifecycle).await,
                Ok(false) => {}
                Err(_) => tracing::warn!("disconnect before login timed out"),
            }
        }
        Self::notify_extension_logout_snapshot(&lifecycle).await;
        if let Some(mut engine) = engine {
            engine.close_account_storage().await;
        }
        Ok(generation)
    }

    /// 登录入口：按用户初始化存储、建立连接并切换为新会话。
    ///
    /// - 会先执行一次 [`Self::logout`]，确保会话隔离；
    /// - `before_connect` 可在建连前注册事件监听；
    /// - 被踢下线 / token 过期将由内部 watcher 自动终止会话（等价登出）。
    ///
    /// 准备登录会话：打开 per-user 本地库、装配引擎，但**不连网**。
    ///
    /// 配合 [`Self::connect`] 实现「初始化前置、登录只做网络」：App 启动即可对
    /// 「上次登录用户」调用 `prepare`，把开库 / 迁移 / 建引擎 / 待发队列恢复等本地重活
    /// 移出登录关键路径；待拿到 token 再 [`Self::connect`]，登录仅剩连接 + 首次同步。
    ///
    /// 幂等：对任意 user 重复调用都会先清理旧会话、丢弃未连接引擎，再按新 user 重建本地栈。
    #[tracing::instrument(skip(self, db), fields(user_id = %user_id))]
    pub(crate) async fn prepare_account(&self, user_id: &str, db: LoginDbKind) -> Result<()> {
        self.prepare_session(user_id, db).await.map(|_| ())
    }

    pub(crate) async fn prepare_account_events(
        &self,
        user_id: &str,
        db: LoginDbKind,
    ) -> Result<crate::events::SharedEventReceiver> {
        let generation = self.prepare_session(user_id, db).await?;
        let current = self.device.inner.read().await;
        if current.session_generation != generation {
            return Err(Self::not_connected());
        }
        let engine = current.engine.as_ref().ok_or_else(Self::not_connected)?;
        Ok(engine.bus().subscribe_shared_raw())
    }

    async fn prepare_session(&self, user_id: &str, db: LoginDbKind) -> Result<u64> {
        if user_id.is_empty() || user_id.trim() != user_id {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "invalid account id",
            ));
        }
        let snap = {
            let g = self.device.inner.read().await;
            (
                g.environment.clone(),
                g.sdk_config.clone(),
                g.data_root.clone(),
                g.http_request_context.clone(),
                g.extension_components.clone(),
                g.connection.clone(),
                g.connect_token_refresher.clone(),
                g.configured_config.clone(),
                // 上一个会话属于谁：决定发件箱是原样恢复（同一用户）还是清空（换了用户）。
                g.current_user_id
                    .clone()
                    .or_else(|| g.last_session_user.clone()),
                g.last_network.clone(),
                // 上一个会话的刷新令牌保管处：换了账号时用它删掉上一个账号的刷新令牌。
                g.refresh_token_vault.clone(),
                // 宿主的插件界面资料：属于宿主，跨会话保留。
                g.plugin_host.clone(),
                g.session_generation,
                g.media_transcoder.clone(),
            )
        };
        let opening_generation = self.logout_for_login(snap.12).await?;
        let data_root = account_data_root(snap.2, snap.1.as_ref()).await?;
        // 以构建期配置为底叠 overlay（只拿默认值作底会把宿主在构建期配好的项在登录那一刻顶掉）。
        let config = match snap.7 {
            Some(base) => crate::runtime::assembler::account_config::merge_sdk_config_onto(
                base,
                snap.1.as_ref(),
            ),
            None => merge_sdk_config(snap.1.as_ref()),
        };
        let app = config
            .app_id
            .as_deref()
            .unwrap_or(crate::domain::config::model::defaults::DEFAULT_APP_ID);
        let scoped_store = matches!(&db, LoginDbKind::Open(_));
        let vault = refresh_token_vault_for(&db, app);
        let OpenedAccountStore { stores, resources } = self
            .open_account_store(
                db,
                &data_root,
                app,
                user_id,
                opening_generation,
                #[cfg(target_arch = "wasm32")]
                snap.5.as_deref(),
            )
            .await?;
        let mut assembly = AssemblyOptions {
            config,
            stores: Some(stores),
            connection: snap.5.clone(),
            plugin_host: Some(snap.11.clone()),
            media_transcoder: snap.13.clone(),
            network_available: snap.9.as_ref().is_none_or(|network| network.available),
            extensions: snap.4,
            ..AssemblyOptions::default()
        };
        assembly.http_request_context = fork_account_http(snap.3.as_deref(), snap.6.clone()).await;
        let mut inner = assemble(assembly)?;
        inner.environment = snap.0;
        inner.sdk_config = snap.1;
        inner.data_root = Some(data_root);
        // 宿主装的续期回调跨会话保留：它属于宿主，不属于某一次登录。
        inner.connect_token_refresher = snap.6;
        inner.refresh_token_vault = vault.clone();
        inner.plugin_host = snap.11;
        inner.media_transcoder = snap.13;
        inner.current_user_id = Some(user_id.to_string());
        inner.last_session_user = Some(user_id.to_string());
        let previous_user = match snap.8 {
            Some(previous) => Some(previous),
            None => match inner.data_root.as_deref() {
                Some(root) => read_last_session_user(root).await,
                None => None,
            },
        };
        // 没有任何记录（首次使用、浏览器里刷新）按同一用户处理：本库里的待发本来就属于这个用户。
        let same_user = previous_user
            .as_deref()
            .is_none_or(|previous| previous == user_id);
        inner
            .engine
            .as_mut()
            .ok_or_else(Self::not_connected)?
            .account_storage = resources;
        let root = inner.data_root.clone();
        let prepared_generation = self
            .publish_prepared_account(PreparedAccount {
                inner,
                opening_generation,
                user_id,
                preserve_outbox: scoped_store || same_user,
                same_user,
                previous_user,
                previous_vault: snap.10.or(vault),
                applied_network: snap.9,
            })
            .await?;
        self.in_session_generation(prepared_generation, async {
            if let Some(root) = root.as_deref() {
                write_last_session_user(root, user_id).await;
            }
            self.finish_extension_login(prepared_generation).await;
            Ok(prepared_generation)
        })
        .await
    }

    async fn open_account_store(
        &self,
        db: LoginDbKind,
        data_root: &std::path::Path,
        app: &str,
        user_id: &str,
        opening_generation: u64,
        #[cfg(target_arch = "wasm32")] connection: Option<&ConnectionRuntime>,
    ) -> Result<OpenedAccountStore> {
        let OpenedAccountStore { stores, resources } = self
            .in_session_generation(opening_generation, async {
                match db {
                    LoginDbKind::Open(opener) => {
                        opener
                            .open_managed(
                                data_root,
                                app,
                                user_id,
                                #[cfg(target_arch = "wasm32")]
                                connection
                                    .and_then(|runtime| runtime.web_storage_deployment())
                                    .map(str::to_owned),
                            )
                            .await
                    }
                    LoginDbKind::Provided(stores) => Ok(OpenedAccountStore {
                        stores: *stores,
                        resources: None,
                    }),
                }
            })
            .await?;
        stores.require_reliable_outbox()?;
        Ok(OpenedAccountStore { stores, resources })
    }

    async fn publish_prepared_account(&self, account: PreparedAccount<'_>) -> Result<u64> {
        let PreparedAccount {
            mut inner,
            opening_generation,
            user_id,
            preserve_outbox,
            same_user,
            previous_user,
            previous_vault,
            mut applied_network,
        } = account;
        let engine = inner.engine.as_ref().ok_or_else(Self::not_connected)?;
        self.in_session_generation(
            opening_generation,
            engine.prepare_account(user_id, preserve_outbox),
        )
        .await?;
        inner.session_generation = opening_generation.wrapping_add(1);
        let apis = self.connected_apis_from_inner(&inner)?;
        let prepared_generation = inner.session_generation;
        loop {
            let mut current = self.device.inner.write().await;
            if current.session_generation != opening_generation {
                return Err(Self::not_connected());
            }
            if current.last_network != applied_network {
                applied_network = current.last_network.clone();
                if let Some(network) = applied_network.as_ref() {
                    let changed = inner.connection.as_ref().is_some_and(|access| {
                        access.report_network(
                            network.available,
                            network.interface.as_deref(),
                            network.fingerprint_hint.as_deref(),
                        )
                    });
                    drop(current);
                    self.in_session_generation(opening_generation, async {
                        engine
                            .link()
                            .network_changed(network.available, changed)
                            .await;
                        Ok(())
                    })
                    .await?;
                    continue;
                }
            }
            // 换了账号：上一个账号存着的刷新令牌不再留。冷启动时没有上一个会话的保管处，用这一次的
            // （宿主的安全存储是同一个，按用户分项）。
            if !same_user
                && let Some(previous) = previous_user.as_deref()
                && let Some(previous_vault) = previous_vault.as_ref()
            {
                previous_vault.clear(previous).await;
            }
            if let (Some(previous), Some(next)) = (&current.connection, &inner.connection) {
                next.set_protocol_mode(previous.protocol_mode());
            }
            self.restore_push_receipts(&inner).await;
            inner.last_network = current.last_network.clone();
            *current = inner;
            self.store_state_snapshot(SdkState::Disconnected);
            self.store_session_generation_snapshot(prepared_generation);
            self.attach_push_inbox(&current);
            if let Some(engine) = current.engine.as_ref() {
                self.device
                    .account_followers
                    .publish(&engine.bus().clone().into_session_events());
            }
            self.store_connected_apis_snapshot(apis);
            return Ok(prepared_generation);
        }
    }

    /// 一步登录：[`Self::prepare`] + [`Self::connect`] 的组合，供不做预热的调用方使用。
    ///
    /// `before_connect` 在 `prepare` 之后、建连之前回调，可在此注册事件监听
    /// （预热路径下等价于在 `prepare` 与 `connect` 之间订阅事件）。
    #[tracing::instrument(skip(self, explicit_token, db, before_connect), fields(user_id = %user_id))]
    pub(crate) async fn login_account<F>(
        &self,
        user_id: &str,
        explicit_token: Option<&str>,
        db: LoginDbKind,
        before_connect: F,
    ) -> Result<AccountSnapshot>
    where
        F: FnOnce(crate::events::SessionEvents, Arc<AccountSnapshot>) + Send + 'static,
    {
        let generation = self.prepare_session(user_id, db).await?;
        let (bus, messages) = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return Err(Self::not_connected());
            }
            let engine = g.engine.as_ref().ok_or_else(Self::not_connected)?;
            (
                engine.bus().clone().into_session_events(),
                self.connected_apis_from_inner(&g)?,
            )
        };
        before_connect(bus, messages);
        self.connect_internal(user_id, explicit_token, generation)
            .await
    }

    /// 启动或恢复当前准备好的账号的链路，返回该账号的 API 快照。
    ///
    /// [`Self::disconnect`] 后可省略 token，继续使用当前会话凭据。
    /// 使用 [`Self::connection_status`] 跟踪链路就绪，认证成功后发件箱自动续发。
    #[tracing::instrument(skip(self, explicit_token), fields(user_id = %user_id))]
    pub(crate) async fn connect_account(
        &self,
        user_id: &str,
        explicit_token: Option<&str>,
        generation: u64,
    ) -> Result<AccountSnapshot> {
        self.connect_internal(user_id, explicit_token, generation)
            .await
    }

    #[tracing::instrument(skip(self, explicit_token), fields(user_id = %user_id))]
    pub(super) async fn connect_internal(
        &self,
        user_id: &str,
        explicit_token: Option<&str>,
        generation: u64,
    ) -> Result<AccountSnapshot> {
        // 宿主此前报过的前后台带进这次会话（平台常在登录前就报过，之后对相同状态去重）。被系统在后台
        // 拉起的进程若按前台建连，服务端会以为这台设备自己提示新消息，不再转给推送。
        let foreground = self.is_app_foreground_snapshot();
        // Link startup adopts the prepared account. A new socket must not retire
        // the Facades or operations obtained while that account was offline.
        let (link_generation, link) = {
            let mut g = self.device.inner.write().await;
            if g.session_generation != generation
                || g.current_user_id
                    .as_deref()
                    .is_some_and(|prepared| prepared != user_id)
            {
                return Err(Self::not_connected());
            }
            let engine = g.engine.as_ref().ok_or_else(Self::not_connected)?;
            let (link, user_store) = engine.link_start_parts();
            if g.connection
                .as_ref()
                .is_none_or(|runtime| !Arc::ptr_eq(runtime, link.connection()))
            {
                return Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "prepare or log in after initialising Core endpoints",
                ));
            }
            link.connection().endpoint_store()?;
            let bus = engine.bus().clone();
            let clock = engine.server_clock().clone();
            let first_start = !g.link_watchers_started;
            if first_start {
                self.restore_push_receipts(&g).await;
            }
            // 令牌已在当前会话中时，保留它及 HTTP 鉴权上下文。SDK 托管签发由链路负责。
            let token = match explicit_token.map(str::trim).filter(|t| !t.is_empty()) {
                Some(token) => Some(token.to_owned()),
                None if g.connect_token.is_some() || Self::sdk_auth_from_inner(&g).is_some() => {
                    None
                }
                None => Some(resolve_connect_token(user_id, None)?),
            };
            engine.adopt_app_state(foreground);
            engine.adopt_notification_host(self.device.notification_host.clone());
            engine.adopt_reach_facts(self.device.reach_facts.clone());

            let app_id = Self::resolve_app_id(&g);
            if let Some(context) = g.http_request_context.as_ref() {
                if first_start {
                    context.clear_scoped_context().await;
                }
                if let Some(token) = token.as_ref() {
                    context.set_auth_context(token.clone(), None).await;
                } else if first_start && g.connect_token.is_none() {
                    context.set_auth_context(String::new(), None).await;
                }
                context.ensure_identity(user_id, &app_id).await;
            }
            if let Some(token) = token {
                g.connect_token = Some(token);
            }
            if g.current_user_id.is_none() {
                *user_store.write().await = user_id.to_string();
                g.current_user_id = Some(user_id.to_string());
                g.session_generation = g.session_generation.wrapping_add(1);
                self.store_session_generation_snapshot(g.session_generation);
            }
            let link_generation = g.session_generation;
            if first_start {
                g.link_watchers_started = true;
                self.store_state_snapshot(SdkState::Connecting);
                self.attach_push_inbox(&g);
                if self.active_connected_apis_snapshot().is_none() {
                    self.store_connected_apis_snapshot(self.connected_apis_from_inner(&g)?);
                }
                self.spawn_server_clock_watcher(link_generation, clock);
                self.spawn_state_snapshot_watcher(link_generation, bus);
                self.spawn_token_refresh_watcher(link_generation);
            }
            (link_generation, link)
        };
        let tokens = Arc::new(super::session_watchers::SessionTokens::new(
            self,
            link_generation,
        ));
        self.in_session_generation(link_generation, async {
            link.app_state(foreground).await;
            link.start(user_id, tokens).await?;
            self.notify_extension_connect_best_effort(link_generation)
                .await;
            self.attach_push_session(link_generation).await;
            self.read_active_apis().await
        })
        .await
    }

    /// 主动停止链路及自动重连，直至再次调用 [`Self::connect`]。
    /// 当前账号、凭据、本地 API、事件订阅和离线发件箱继续可用。
    pub(crate) async fn stop_link(&self, generation: u64) -> Result<()> {
        let (link, lifecycle) = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return Err(Self::not_connected());
            }
            let Some(engine) = g.engine.as_ref() else {
                return Ok(());
            };
            (engine.link().clone(), self.extension_lifecycle_snapshot(&g))
        };
        self.in_session_generation(generation, async {
            if link.stop().await {
                Self::notify_extension_disconnect_snapshot(&lifecycle).await;
            }
            Ok(())
        })
        .await
    }
}

async fn account_data_root(
    existing: Option<std::path::PathBuf>,
    overlay: Option<&SdkConfigOverlay>,
) -> Result<std::path::PathBuf> {
    if let Some(path) = existing {
        return Ok(path);
    }
    let path = resolve_sdk_data_root(overlay.and_then(|cfg| cfg.data_url.as_deref()))?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = path.clone();
        crate::runtime::executor::run_blocking(move || super::create_data_directory(&path)).await?;
    }
    Ok(path)
}

async fn fork_account_http(
    context: Option<&HttpRequestContext>,
    refresher: Option<Arc<dyn crate::domain::ConnectTokenRefresher>>,
) -> Option<Arc<HttpRequestContext>> {
    let ctx = context?;
    let context = Arc::new(ctx.fork_auth_scope());
    if let Some(refresher) = refresher {
        context
            .set_core_bearer_renewal(Some(Arc::new(
                crate::runtime::session::credentials::ConnectTokenRenewal(refresher),
            )))
            .await;
    }
    Some(context)
}

/// 以加密本地库登录时，刷新令牌与库密钥放进同一个宿主安全存储（同一组命名空间与应用，用途不同）。
/// 其它登录方式宿主没有给安全存储，刷新令牌只在内存里。
fn refresh_token_vault_for(
    db: &LoginDbKind,
    app: &str,
) -> Option<super::refresh_vault::RefreshTokenVault> {
    let LoginDbKind::Open(opener) = db else {
        return None;
    };
    opener.credential_store(app).map(|(store, namespace, app)| {
        super::refresh_vault::RefreshTokenVault::new(store, &namespace, &app)
    })
}

/// 上一个会话的用户（原生端记在数据根下，冷启动也能判断「同一用户」）。
#[cfg(not(target_arch = "wasm32"))]
async fn read_last_session_user(data_root: &std::path::Path) -> Option<String> {
    tokio::fs::read_to_string(data_root.join(LAST_SESSION_USER_FILE))
        .await
        .ok()
        .map(|user| user.trim().to_owned())
        .filter(|user| !user.is_empty())
}

#[cfg(target_arch = "wasm32")]
async fn read_last_session_user(_data_root: &std::path::Path) -> Option<String> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
async fn write_last_session_user(data_root: &std::path::Path, user_id: &str) {
    if let Err(error) = tokio::fs::write(data_root.join(LAST_SESSION_USER_FILE), user_id).await {
        tracing::debug!(%error, "recording the last session user failed");
    }
}

#[cfg(target_arch = "wasm32")]
async fn write_last_session_user(_data_root: &std::path::Path, _user_id: &str) {}

#[cfg(not(target_arch = "wasm32"))]
const LAST_SESSION_USER_FILE: &str = "last_session_user";
