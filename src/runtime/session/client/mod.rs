//! [`ClientRuntime`]：初始化、登录、登出与消息/会话 API（单一入口）。
//!
//! 内部为 [`tokio::sync::RwLock`]：同步读路径使用 `try_read`（禁止 `blocking_read`），避免在 `#[tokio::main]` 或异步任务中 panic。

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use arc_swap::ArcSwapOption;
use tokio::sync::RwLock;

use crate::CoreSdkError;
use crate::application::commands::notification::NotificationHandlerRegistry;
use crate::domain::SdkState;
use crate::error::{ErrorCode, Result};
use crate::events::EventBus;
use crate::extension::ExtensionRuntime;
use crate::extension::metrics::{MetricsRecorder, MetricsSnapshot};
use crate::extension::storage::StoreProvider;
use crate::infrastructure::transport::http::HttpRequestContext;
use crate::runtime::SdkEngine;
use crate::runtime::assembler::ExtensionComponents;
use crate::runtime::assembler::account_config::{SdkConfigOverlay, resolve_sdk_data_root};
use crate::runtime::session::AccountSnapshot;
use crate::runtime::session::{SessionEndSignal, SessionEndWatch};
use flare_im_transport::HeartbeatAppState;
use std::future::Future;

use crate::runtime::executor::spawn_background;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

mod extension_lifecycle;
mod facades;
mod link_api;
mod notification_api;
mod push_api;
mod refresh_vault;
mod session_lifecycle;
mod session_watchers;
mod sync_api;

#[derive(
    Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub struct NetworkChangeEvent {
    /// Whether the host currently has a usable network route.
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expensive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metered: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 平台给的粗粒度网络标识（原生：Wi-Fi 网关 IP 前缀 / 蜂窝 MCC-MNC；Web：`navigator.connection.type`）。
    /// 只在本地与 `interface` 一起哈希成网络指纹，健康记录按它分开；不上报，不要传 SSID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint_hint: Option<String>,
}

/// 服务端时钟的估计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerClockEstimate {
    /// 服务端时钟减本机时钟（毫秒）；还没有估计时为 0，即本机时钟。
    pub offset_ms: i64,
    /// 是否已有估计：本次会话收到过服务端打了时间戳的载荷帧。
    pub estimated: bool,
}

#[derive(Debug, Clone)]
pub struct RuntimeHealthSnapshot {
    pub metrics_enabled: bool,
    pub state: SdkState,
    pub session_generation: u64,
    pub raw_subscriber_dropped_total: u64,
    pub metrics: MetricsSnapshot,
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_im_background<F>(future: F)
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    spawn_background(async move {
        let _ = future.await;
    });
}

#[cfg(target_arch = "wasm32")]
fn spawn_im_background<F>(future: F)
where
    F: Future<Output = ()> + 'static,
{
    spawn_background(future);
}

#[derive(Default)]
pub(crate) struct IMClientInner {
    pub environment: Option<String>,
    pub sdk_config: Option<SdkConfigOverlay>,
    /// 构建期传入的完整配置。登录重建会话时以它为底叠 overlay，而不是以默认值为底——
    /// 否则宿主在构建期配好的接入配置等会在登录那一刻被默认值顶掉。
    pub configured_config: Option<crate::runtime::assembler::device_config::SdkConfig>,
    /// 接入运行时（目录、健康簿、选路）。跨会话共用：属于设备与网络，不属于某次登录。
    pub connection: Option<Arc<crate::runtime::link::ConnectionRuntime>>,
    /// 宿主最后一次报的网络状态（`notify_network_change` 的完整输入）。平台常在登录之前首报、之后对
    /// 相同状态去重不再重报：之后新建的接入运行时与链路状态机都从它起步。没报过为 `None`（视为可用）。
    pub last_network: Option<NetworkChangeEvent>,
    /// 上一个准备过的会话用户：同一用户重新 prepare 时恢复发件箱，换了用户才清空。
    pub last_session_user: Option<String>,
    pub data_root: Option<PathBuf>,
    pub current_user_id: Option<String>,
    pub connect_token: Option<String>,
    /// 长效刷新令牌（SDK 托管形态由网关下发）。接入令牌过期后凭它换新，支撑 7x24。
    pub refresh_token: Option<String>,
    /// 刷新令牌在宿主安全存储里的保管处（以加密本地库登录时才有）：进程重启后无界面也能凭它
    /// 换出连接令牌。属于这一次 prepare 的用户。
    pub refresh_token_vault: Option<refresh_vault::RefreshTokenVault>,
    /// 宿主托管令牌时的续期回调（见 [`crate::domain::ConnectTokenRefresher`]）。
    pub connect_token_refresher: Option<Arc<dyn crate::domain::ConnectTokenRefresher>>,
    pub engine: Option<SdkEngine>,
    pub apis: Option<AccountSnapshot>,
    pub notification_registry: Option<Arc<NotificationHandlerRegistry>>,
    pub extension_runtime: Option<Arc<ExtensionRuntime>>,
    pub extension_components: ExtensionComponents,
    pub http_request_context: Option<Arc<HttpRequestContext>>,
    /// 宿主声明的插件界面资料（`plugin.set_host_profile`）。属于宿主，跨会话共用：每个会话的
    /// [`CapabilityApi`] 拿同一个槽。
    pub plugin_host: Arc<crate::runtime::extension::host::PluginHostSlot>,
    pub session_generation: u64,
    pub link_watchers_started: bool,
    pub metrics: MetricsRecorder,
}

/// 唯一 SDK 句柄：[`Self::init`] → [`Self::login`]，或 [`Self::builder`] → [`Self::connect`]。
#[derive(Clone)]
pub struct ClientRuntime {
    device: Arc<DeviceRuntime>,
}

struct DeviceRuntime {
    inner: RwLock<IMClientInner>,
    session_snapshot: ArcSwapOption<AccountSnapshot>,
    state_snapshot: AtomicU8,
    session_generation_snapshot: Arc<AtomicU64>,
    app_foreground: tokio::sync::watch::Sender<bool>,
    session_end: SessionEndSignal,
    push_lifecycle: Arc<crate::runtime::notification::push::lifecycle::PushLifecycle>,
    push_inbox: Arc<crate::runtime::notification::push::inbox::PushInbox>,
    notification_host: Arc<crate::runtime::notification::NotificationHost>,
    extension_slots: crate::extension::ExtensionSlots,
    account_followers: crate::runtime::event_bus::AccountFollowers,
}

impl Drop for DeviceRuntime {
    fn drop(&mut self) {
        // Push receipts can still own the generation counter when the client is released.
        self.session_generation_snapshot
            .fetch_add(1, Ordering::Release);
    }
}

#[derive(Clone)]
pub(crate) struct WeakClientRuntime(Weak<DeviceRuntime>);

impl WeakClientRuntime {
    pub(crate) fn upgrade(&self) -> Option<ClientRuntime> {
        self.0.upgrade().map(|device| ClientRuntime { device })
    }
}

impl ClientRuntime {
    /// 创建一个空的 SDK 客户端句柄。
    ///
    /// 仅创建内存中的客户端壳，不会触发网络连接或磁盘初始化；
    /// 需后续调用 [`Self::init`] + [`Self::login`]（或 builder 路径）进入可用态。
    #[must_use]
    pub fn new() -> Self {
        Self::from_inner(IMClientInner::default())
    }

    /// This client's state of type `T`, created with `init` on first use and shared by
    /// every clone of the client. Extensions keep their per-client state here.
    pub fn extension_state<T: std::any::Any + Send + Sync>(
        &self,
        init: impl FnOnce() -> T,
    ) -> Arc<T> {
        self.device.extension_slots.get_or_insert_with(init)
    }

    /// All extension state of this client, as the bindings hand it to extension dispatchers.
    pub fn extension_slots(&self) -> crate::extension::ExtensionSlots {
        self.device.extension_slots.clone()
    }

    pub(crate) fn from_inner(inner: IMClientInner) -> Self {
        let generation = inner.session_generation;
        let state = inner
            .engine
            .as_ref()
            .map(|engine| engine.state())
            .unwrap_or(SdkState::Disconnected);
        Self {
            device: Arc::new(DeviceRuntime {
                inner: RwLock::new(inner),
                session_snapshot: ArcSwapOption::empty(),
                state_snapshot: AtomicU8::new(state.as_u8()),
                session_generation_snapshot: Arc::new(AtomicU64::new(generation)),
                app_foreground: tokio::sync::watch::Sender::new(true),
                session_end: SessionEndSignal::new(),
                push_lifecycle: Arc::default(),
                push_inbox: Arc::default(),
                notification_host: Arc::default(),
                extension_slots: Default::default(),
                account_followers: Default::default(),
            }),
        }
    }

    /// Hands `attach` every account this client publishes, before the account connects.
    pub(crate) fn follow_account_events(
        &self,
        attach: impl Fn(crate::events::SessionEvents) + Send + Sync + 'static,
    ) -> crate::events::Subscription {
        self.device.account_followers.add(Arc::new(attach))
    }

    pub(crate) fn downgrade(&self) -> WeakClientRuntime {
        WeakClientRuntime(Arc::downgrade(&self.device))
    }

    fn not_connected() -> CoreSdkError {
        CoreSdkError::localized(ErrorCode::NotConnected, "SDK not connected")
    }

    fn lock_busy() -> CoreSdkError {
        CoreSdkError::localized(ErrorCode::InternalError, "ClientRuntime lock busy")
    }

    fn resolve_app_id(g: &IMClientInner) -> String {
        g.sdk_config
            .as_ref()
            .and_then(|c| c.app_id.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| {
                g.configured_config
                    .as_ref()
                    .and_then(|config| config.app_id.clone())
                    .filter(|app| !app.is_empty())
            })
            .map(crate::domain::config::model::defaults::normalize_app_id)
            .unwrap_or_else(|| "0".to_string())
    }

    fn store_state_snapshot(&self, state: SdkState) {
        self.device
            .state_snapshot
            .store(state.as_u8(), Ordering::Release);
    }

    fn load_state_snapshot(&self) -> SdkState {
        SdkState::from_u8(self.device.state_snapshot.load(Ordering::Acquire))
    }

    fn store_session_generation_snapshot(&self, generation: u64) {
        self.device
            .session_generation_snapshot
            .store(generation, Ordering::Release);
        // 世代一变，上一代会话的监视器就该收手（登出、重新登录、终止都走这里）。
        self.device.session_end.notify();
    }

    /// 给第 `generation` 代会话的监视器用：会话结束（世代变化或客户端销毁）时返回。
    fn session_end_watch(&self, generation: u64) -> SessionEndWatch {
        self.device
            .session_end
            .watch(&self.device.session_generation_snapshot, generation)
    }

    fn load_session_generation_snapshot(&self) -> u64 {
        self.device
            .session_generation_snapshot
            .load(Ordering::Acquire)
    }

    fn store_heartbeat_app_state_snapshot(&self, state: HeartbeatAppState) {
        self.device
            .app_foreground
            .send_replace(matches!(state, HeartbeatAppState::Foreground));
    }

    fn is_app_foreground_snapshot(&self) -> bool {
        *self.device.app_foreground.borrow()
    }

    /// 应用前后台（true 为前台），宿主经 `lifecycle.set_app_state` 报来；没报过时为前台。
    /// 扩展据此决定只在前台做的事（如活动轮询）：`changed().await` 等下一次变化，
    /// 不用再让宿主把前后台另传一遍。
    pub fn app_foreground(&self) -> tokio::sync::watch::Receiver<bool> {
        self.device.app_foreground.subscribe()
    }

    fn clear_session_snapshot(&self) {
        self.device.push_lifecycle.detach();
        self.device.push_inbox.detach();
        self.device.push_inbox.receipts().detach();
        self.device.session_snapshot.store(None);
    }

    fn store_connected_apis_snapshot(&self, apis: Arc<AccountSnapshot>) {
        self.device.session_snapshot.store(Some(apis));
    }

    fn active_connected_apis_snapshot(&self) -> Option<Arc<AccountSnapshot>> {
        self.device
            .session_snapshot
            .load_full()
            .filter(|apis| apis.session_generation() == self.load_session_generation_snapshot())
    }

    /// Run one operation against its captured login, including same-account relogins.
    /// Dropping the losing future cancels pending reads before they can publish a result.
    pub async fn in_session_generation<T>(
        &self,
        generation: u64,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        self.session_end_watch(generation).run(operation).await
    }

    fn connected_apis_from_inner(&self, g: &IMClientInner) -> Result<Arc<AccountSnapshot>> {
        let apis = g.apis.as_ref().ok_or_else(Self::not_connected)?;
        Ok(Arc::new(apis.for_session(
            g.session_generation,
            self.session_end_watch(g.session_generation),
        )))
    }

    pub(crate) fn connected_apis_sync(&self) -> Result<Arc<AccountSnapshot>> {
        if let Some(apis) = self.active_connected_apis_snapshot() {
            return Ok(apis);
        }

        let g = self.read_active_inner()?;
        let apis = self.connected_apis_from_inner(&g)?;
        self.store_connected_apis_snapshot(apis.clone());
        drop(g);
        Ok(apis)
    }

    // Local APIs belong to the prepared user session, not to a socket state.
    // Remote operations enforce their own transport requirements.
    fn inner_session_active(&self, g: &IMClientInner) -> bool {
        g.current_user_id
            .as_ref()
            .is_some_and(|id| !id.trim().is_empty())
    }

    /// 同步 API 使用的读锁：在 Tokio worker 上 **禁止** `blocking_read`，必须用 `try_read`。
    pub(crate) fn read_inner(&self) -> Result<tokio::sync::RwLockReadGuard<'_, IMClientInner>> {
        self.device.inner.try_read().map_err(|_| Self::lock_busy())
    }

    fn read_active_inner(&self) -> Result<tokio::sync::RwLockReadGuard<'_, IMClientInner>> {
        let g = self.read_inner()?;
        if self.inner_session_active(&g) {
            Ok(g)
        } else {
            Err(Self::not_connected())
        }
    }

    /// 异步读锁：IPC 热路径应优先使用，避免 `try_read` 在写锁排队时返回 lock busy。
    pub(crate) async fn read_inner_async(
        &self,
    ) -> Result<tokio::sync::RwLockReadGuard<'_, IMClientInner>> {
        Ok(self.device.inner.read().await)
    }

    pub(crate) fn with_engine<R>(&self, f: impl FnOnce(&SdkEngine) -> R) -> Result<R> {
        let g = self.read_inner()?;
        let e = g.engine.as_ref().ok_or_else(Self::not_connected)?;
        Ok(f(e))
    }

    pub(crate) async fn with_engine_async<R>(&self, f: impl FnOnce(&SdkEngine) -> R) -> Result<R> {
        let g = self.read_inner_async().await?;
        let e = g.engine.as_ref().ok_or_else(Self::not_connected)?;
        Ok(f(e))
    }

    pub(crate) async fn read_assembled_apis(&self) -> Result<Arc<AccountSnapshot>> {
        if let Some(apis) = self.active_connected_apis_snapshot() {
            return Ok(apis);
        }
        let current = self.device.inner.read().await;
        self.connected_apis_from_inner(&current)
    }

    /// 登录成功后导出 Facade 快照，供 Tauri `SdkState` 缓存（避免每条 IPC 抢 `ClientRuntime` 锁）。
    pub(crate) async fn read_active_apis(&self) -> Result<AccountSnapshot> {
        if let Some(apis) = self.active_connected_apis_snapshot() {
            return Ok(apis.as_ref().clone());
        }

        let g = self.read_inner_async().await?;
        if !self.inner_session_active(&g) {
            return Err(Self::not_connected());
        }
        let apis = self.connected_apis_from_inner(&g)?;
        self.store_connected_apis_snapshot(apis.clone());
        drop(g);
        Ok(apis.as_ref().clone())
    }

    /// 初始化运行环境与 SDK 配置快照。
    ///
    /// - 更新本地配置，不建立 IM 连接；配置稳定设备和 Core HTTP 后可恢复旧推送撤销；
    /// - 若传入 `sdkConfig.dataUrl`，会解析为数据根；未传则使用 SDK 默认系统数据目录；
    /// - 会确保数据根存在，登录时按用户自动创建 SQLite 与媒体缓存目录；
    /// - 后续 [`Self::login`] 会基于该配置构建实际存储与连接参数。
    pub(crate) async fn initialize(
        &self,
        environment: Option<String>,
        sdk_config: Option<SdkConfigOverlay>,
    ) -> Result<()> {
        let mut g = self.device.inner.write().await;
        let merged = crate::runtime::assembler::account_config::merge_sdk_config_onto(
            g.configured_config.clone().unwrap_or_default(),
            sdk_config.as_ref(),
        );
        let environment = environment.or_else(|| g.environment.clone());
        let allow_cleartext = matches!(environment.as_deref(), Some("development" | "dev"));
        let direct = merged
            .endpoints
            .clone()
            .map(|value| value.validate(allow_cleartext))
            .transpose()?;
        if self.has_active_session() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "end the active session before reinitialising; use connection.replaceEndpoints to change addresses",
            ));
        }
        // SDK 托管令牌只走 Core API：签发路径写成绝对地址等在这里就报配置错误，不等到登录。
        if let Some(auth) = merged.auth.as_ref() {
            auth.token_path()?;
        }
        let data_root =
            resolve_sdk_data_root(sdk_config.as_ref().and_then(|cfg| cfg.data_url.as_deref()))?;
        let connection = Arc::new(crate::runtime::link::ConnectionRuntime::new(
            direct,
            allow_cleartext,
        ));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let root = data_root.clone();
            let connection = connection.clone();
            crate::runtime::executor::run_blocking(move || {
                create_data_directory(&root)?;
                connection.heartbeat_learning.persist_under(&root);
                Ok(())
            })
            .await?;
        }
        // Invalidate an account open started against the preceding configuration.
        g.session_generation = g.session_generation.wrapping_add(1);
        self.store_session_generation_snapshot(g.session_generation);
        self.device.push_lifecycle.detach();
        g.environment = environment;
        if let Some(previous) = &g.connection {
            connection.set_protocol_mode(previous.protocol_mode());
        }
        if let Some(network) = g.last_network.as_ref() {
            connection.report_network(
                network.available,
                network.interface.as_deref(),
                network.fingerprint_hint.as_deref(),
            );
        }
        g.connection = Some(connection);
        g.data_root = Some(data_root);
        g.sdk_config = sdk_config;
        drop(g);
        self.configure_push_transport().await;
        self.reconcile_push_in_background();
        Ok(())
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "dev-proofs"))]
    pub(crate) async fn proof_packet_sender(
        &self,
    ) -> Option<Arc<crate::infrastructure::transport::socket::PacketSender>> {
        let state = self.device.inner.read().await;
        state.engine.as_ref().map(|engine| engine.sender().clone())
    }

    pub(crate) async fn plugin_host_slot(
        &self,
    ) -> Arc<crate::runtime::extension::host::PluginHostSlot> {
        self.device.inner.read().await.plugin_host.clone()
    }

    /// Set or clear the host's trusted base URL for plugin private uploads.
    pub async fn set_plugin_file_origin(&self, origin: Option<&str>) -> Result<()> {
        let (host, config, environment) = {
            let inner = self.device.inner.read().await;
            let base = inner.configured_config.clone().unwrap_or_default();
            let config = crate::runtime::assembler::account_config::merge_sdk_config_onto(
                base,
                inner.sdk_config.as_ref(),
            );
            (inner.plugin_host.clone(), config, inner.environment.clone())
        };
        let client = origin
            .map(|origin| {
                crate::runtime::assembler::platform::plugin_file_client(
                    origin,
                    &config,
                    environment.as_deref(),
                )
            })
            .transpose()?;
        host.set_file_http(client);
        Ok(())
    }

    /// Install native bundle delivery for this client before opening a session.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn install_bundle_delivery(
        &self,
        delivery: Arc<dyn crate::extension::capability::bundle::provider::BundleDelivery>,
    ) -> Result<()> {
        let inner = self.device.inner.write().await;
        if self.has_active_session() || !inner.plugin_host.bundles.install_delivery(delivery) {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "install bundle delivery once, before opening a session",
            ));
        }
        Ok(())
    }

    /// Install the composition's confirmation driver before publishing any account.
    pub async fn install_confirmation_driver(
        &self,
        driver: Arc<
            dyn crate::application::commands::extension::capability_host::ConfirmationDriver,
        >,
    ) -> Result<()> {
        let inner = self.device.inner.write().await;
        if inner.current_user_id.is_some()
            || inner
                .plugin_host
                .capability_host
                .confirmation_driver
                .set(driver)
                .is_err()
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "install confirmation driver once before login",
            ));
        }
        Ok(())
    }

    /// 绑定 / 读取本客户端 CONNECT 时上报的设备标识。
    ///
    /// **契约**：该值必须与登录时签进 `im_connect_token` 的 `device_id` 一致——网关在两侧
    /// 都非空且不相等时直接拒绝连接（设备绑定校验）。组合入口（如IM SDK 的
    /// `FlareAppClient`）应在登录**之前**用本方法确定唯一值，再把同一个值同时用于业务层登录
    /// 与本连接，避免两处各自取值而漂移。
    ///
    /// - 传 `Some` 非空值：写入配置并回显（须在 [`Self::login`] / 建连之前调用）；
    /// - 传 `None` 或空值：只读，返回当前已配置值；未配置则返回 `None`，届时连接会回退到
    ///   进程级临时标识（跨重启会变，token 绑定与多端互踢不可用，见 `SdkConfig::effective_device_id`）。
    pub async fn bind_device_id(&self, device_id: Option<String>) -> Option<String> {
        let requested = device_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned);
        let mut g = self.device.inner.write().await;
        if let Some(id) = requested {
            g.sdk_config.get_or_insert_with(Default::default).device_id = Some(id.clone());
            drop(g);
            self.configure_push_transport().await;
            self.reconcile_push_in_background();
            return Some(id);
        }
        g.sdk_config
            .as_ref()
            .and_then(|cfg| cfg.device_id.as_deref())
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned)
    }

    /// 返回当前配置的 SDK 数据根目录（未传 `dataUrl` 时为 SDK 默认系统数据目录）。
    pub async fn data_root(&self) -> Option<PathBuf> {
        self.device.inner.read().await.data_root.clone()
    }

    /// 基于数据根目录解析一个子路径并确保父目录存在。
    ///
    /// 常用于上层保存附件、缓存或导出文件。若尚未 `init`，会使用 SDK 默认系统数据目录。
    pub async fn resolve_data_subpath(
        &self,
        relative: impl AsRef<std::path::Path>,
    ) -> Result<PathBuf> {
        let root = self
            .data_root()
            .await
            .unwrap_or_else(crate::infrastructure::platform::files::paths::default_sdk_data_root);
        let p = root.join(relative.as_ref());
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(parent) = p.parent() {
            let parent = parent.to_path_buf();
            crate::runtime::executor::run_blocking(move || create_data_directory(&parent)).await?;
        }
        Ok(p)
    }

    /// 返回当前生效的 `(environment, sdkConfig)` 快照。
    pub async fn config_snapshot(&self) -> (Option<String>, Option<SdkConfigOverlay>) {
        let g = self.device.inner.read().await;
        (g.environment.clone(), g.sdk_config.clone())
    }

    /// Runtime health snapshot for diagnostics surfaces and platform SDKs.
    pub(crate) async fn collect_runtime_health(&self) -> RuntimeHealthSnapshot {
        let g = self.device.inner.read().await;
        RuntimeHealthSnapshot {
            metrics_enabled: g.metrics.is_enabled(),
            state: g
                .engine
                .as_ref()
                .map(|engine| engine.state())
                .unwrap_or_else(|| self.load_state_snapshot()),
            session_generation: g.session_generation,
            raw_subscriber_dropped_total: EventBus::raw_subscriber_dropped_total(),
            metrics: g.metrics.snapshot(),
        }
    }

    /// 服务端时钟的估计，从长连接下行帧的服务端时间戳得来（见 [`crate::runtime::link::server_clock::ServerClock`]）。
    ///
    /// 服务端签发的时刻（截止时间、倒计时的终点、冷却结束的时刻）是服务端时钟上的值：宿主拿它们和
    /// 「本机时间 + `offset_ms`」比，而不是和本机时间比，设备时钟快了慢了都不会提前或推迟到点。
    /// 没有会话、或本次会话还没收到服务端的载荷帧时 `estimated` 为 false、`offset_ms` 为 0；宿主此时
    /// 沿用自己上一次拿到的估计，没有就用本机时钟。
    pub(crate) async fn read_server_clock(&self) -> ServerClockEstimate {
        let g = self.device.inner.read().await;
        let estimate = session_watchers::server_clock_of(&g).estimate_ms();
        ServerClockEstimate {
            offset_ms: estimate.unwrap_or(0),
            estimated: estimate.is_some(),
        }
    }

    pub(crate) async fn apply_user_profiles(
        &self,
        profiles: &[crate::domain::UserProfile],
    ) -> Result<()> {
        let generation = self.session_generation_snapshot();
        self.in_session_generation(generation, async {
            let (stores, bus) = self.profile_projection_scope().await?;
            crate::application::commands::people::profile::apply_user_profiles(
                &stores, &bus, profiles,
            )
            .await
        })
        .await
    }

    pub(crate) async fn apply_participant_display(
        &self,
        snapshots: &[crate::domain::ParticipantDisplaySnapshot],
    ) -> Result<()> {
        let generation = self.session_generation_snapshot();
        self.in_session_generation(generation, async {
            let (stores, bus) = self.profile_projection_scope().await?;
            crate::application::commands::people::profile::apply_participant_display(
                &stores, &bus, snapshots,
            )
            .await
        })
        .await
    }

    async fn profile_projection_scope(
        &self,
    ) -> Result<(crate::domain::transaction::StorePorts, EventBus)> {
        self.with_engine_async(|engine| (engine.stores().store_ports(), engine.bus().clone()))
            .await
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn create_data_directory(path: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|error| {
        CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            format!("create SDK data directory failed: {error}"),
        )
    })
}

impl Default for ClientRuntime {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/runtime/session/client/push_journal_tests.rs"]
mod push_journal_tests;
#[cfg(test)]
#[path = "../../../../tests/unit/runtime/session/client/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/session/client/extension_grant_tests.rs"]
mod extension_grant_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/session/client/runtime_observability.rs"]
mod runtime_observability;
