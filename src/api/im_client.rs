//! Device-level client and construction inputs.

use crate::extension::storage::LoginDbKind;
use crate::runtime::assembler::account_config::SdkConfigOverlay;

use std::sync::Arc;

use crate::application::commands::sync::engine::domain::SyncDomain;
use crate::domain::media::port::{MediaProcessor, MediaServiceAdapter, MediaUploader};
use crate::domain::notification::port::NotificationHandler;
use crate::error::Result;
use crate::extension::capability::SdkCapabilityPlugin;
use crate::extension::encryption::{
    ContentEncryptionInterceptor, ConversationEncryptionPolicyResolver,
};
use crate::extension::metrics::MetricsSink;
use crate::extension::middleware::{EventInterceptor, MessageInterceptor};
use crate::extension::storage::StoreProvider;
use crate::extension::sync::SyncTask;
use crate::extension::{ContentCodec, ConversationProjectionSource, ProfileProvider, SdkExtension};
#[cfg(test)]
use crate::runtime::assembler::HttpRequestContext;
pub use crate::runtime::assembler::device_config::{SdkConfig, SdkConfigBuilder};
use crate::runtime::assembler::platform::MediaAdapter;
use crate::runtime::assembler::{AssemblyOptions, assemble};

use super::ConnectedApis;
use crate::runtime::session::{ClientRuntime, RuntimeHealthSnapshot};

/// Device client. Account lifecycle and background work belong to the runtime.
///
/// ```compile_fail
/// use flare_im_core_engine::client::IMClient;
/// async fn account_storage(client: &IMClient) {
///     client.stores_async().await.unwrap();
/// }
/// ```
#[derive(Clone, Default)]
pub struct IMClient {
    pub(crate) runtime: ClientRuntime,
}

impl IMClient {
    /// Create a client before providing account storage or opening a link.
    pub fn new() -> Self {
        Self::default()
    }

    /// Configure a client with explicit storage, platform adapters and extensions.
    pub fn builder() -> IMClientBuilder {
        IMClientBuilder::new()
    }
}

/// IMClient 构建器
///
/// 核心只构建消息和会话能力，其他功能通过扩展注入：
/// - `add_sync_task`: 注册自定义同步任务（extension sync tasks）
/// - `add_message_interceptor`: 消息拦截（端到端加密、内容过滤等）
/// - `add_event_interceptor`: 事件拦截（日志、审计等）
///
/// ```ignore
/// let client = IMClient::builder()
///     .config(SdkConfig::builder().endpoints(CoreEndpoints {
///         base_url: "https://im.example.com".into(),
///         websocket_url: "wss://im.example.com/ws".into(),
///         quic_url: None,
///         media_base_url: None,
///         service_base_urls: Default::default(),
///     }).build())
///     .stores(stores)
///     .add_sync_task(MyBusinessSync::new())    // 扩展：业务同步任务
///     .add_message_interceptor(E2EEncryption::new()) // 扩展：端到端加密
///     .build()?;
/// ```
pub struct IMClientBuilder {
    options: AssemblyOptions,
}

impl IMClientBuilder {
    /// Create a builder with the default SDK configuration.
    pub fn new() -> Self {
        Self {
            options: AssemblyOptions::default(),
        }
    }

    /// 设置 SDK 基础配置（网络、超时、重连等）。
    pub fn config(mut self, config: SdkConfig) -> Self {
        self.options.config = config;
        self
    }

    /// 注入存储实现（必填）。
    ///
    /// 未设置时 [`Self::build`] 返回配置错误。
    pub fn stores(mut self, stores: StoreProvider) -> Self {
        self.options.stores = Some(stores);
        self
    }

    /// Install the host's media service.
    pub fn media_service(mut self, service: Arc<dyn MediaServiceAdapter>) -> Self {
        self.options.extensions.media_adapter = Some(MediaAdapter::Service(service));
        self
    }

    /// Install the host's uploader and optional media preparation strategy.
    pub fn media_upload(
        mut self,
        uploader: Arc<dyn MediaUploader>,
        processor: Option<Arc<dyn MediaProcessor>>,
    ) -> Self {
        self.options.extensions.media_adapter = Some(MediaAdapter::Upload {
            uploader,
            processor,
        });
        self
    }

    /// 使用已有的接入运行时（跨会话共用健康簿与熔断状态）。
    /// Use the named environment when validating the deployment endpoints.
    pub fn environment(mut self, environment: Option<String>) -> Self {
        self.options.environment = environment;
        self
    }

    /// Configure the host's trusted base URL for plugin private uploads.
    pub fn plugin_file_origin(mut self, origin: String) -> Self {
        self.options.plugin_file_origin = Some(origin);
        self
    }

    #[cfg(test)]
    pub(crate) fn http_request_context(mut self, context: Arc<HttpRequestContext>) -> Self {
        self.options.http_request_context = Some(context);
        self
    }

    /// 注册自定义同步任务（支持同步/异步完成）
    pub fn add_sync_task(mut self, task: impl SyncTask + 'static) -> Self {
        self.options.extensions.sync_tasks.push(Arc::new(task));
        self
    }

    /// 注册已装箱的同步任务实现。
    pub fn add_sync_task_arc(mut self, task: Arc<dyn SyncTask>) -> Self {
        self.options.extensions.sync_tasks.push(task);
        self
    }

    /// 注册领域无关同步领域（业务/群/好友等）。实现 [`SyncDomain`] 即接入收敛内核，
    /// 白拿冷启/热启/重连/追赶/优先级/缺口修复——core 不认识其业务规则。
    pub fn add_sync_domain(mut self, domain: impl SyncDomain + 'static) -> Self {
        self.options.extensions.sync_domains.push(Arc::new(domain));
        self
    }

    /// 注册已装箱的同步领域实现。
    pub fn add_sync_domain_arc(mut self, domain: Arc<dyn SyncDomain>) -> Self {
        self.options.extensions.sync_domains.push(domain);
        self
    }

    /// 注册消息拦截器（加密/过滤/富化）
    pub fn add_message_interceptor(
        mut self,
        interceptor: impl MessageInterceptor + 'static,
    ) -> Self {
        self.options
            .extensions
            .message_interceptors
            .push(Arc::new(interceptor));
        self
    }

    /// 注册事件拦截器
    pub fn add_event_interceptor(mut self, interceptor: impl EventInterceptor + 'static) -> Self {
        self.options
            .extensions
            .event_interceptors
            .push(Arc::new(interceptor));
        self
    }

    /// 注册自定义能力插件。
    ///
    /// 插件命名空间由 manifest 声明，注册表负责所有权冲突校验。
    ///
    /// 每个命名空间只能有一个插件所有者；冲突会使 SDK 构建失败。
    pub fn add_capability_plugin(mut self, plugin: impl SdkCapabilityPlugin + 'static) -> Self {
        self.options
            .extensions
            .capability_plugins
            .push(Arc::new(plugin));
        self
    }

    /// 注册已装箱能力插件。
    pub fn add_capability_plugin_arc(mut self, plugin: Arc<dyn SdkCapabilityPlugin>) -> Self {
        self.options.extensions.capability_plugins.push(plugin);
        self
    }

    pub fn add_notification_handler_arc(mut self, handler: Arc<dyn NotificationHandler>) -> Self {
        self.options.extensions.notification_handlers.push(handler);
        self
    }

    pub fn add_profile_provider_arc(mut self, provider: Arc<dyn ProfileProvider>) -> Self {
        self.options.extensions.profile_providers.push(provider);
        self
    }

    pub fn add_conversation_projection_source_arc(
        mut self,
        source: Arc<dyn ConversationProjectionSource>,
    ) -> Self {
        self.options
            .extensions
            .conversation_projection_sources
            .push(source);
        self
    }

    pub fn add_content_codec_arc(mut self, codec: Arc<dyn ContentCodec>) -> Self {
        self.options.extensions.content_codecs.push(codec);
        self
    }

    /// 注册会话加密策略与内容编解码器。
    ///
    /// `Transport` / `None` 档位不改写消息内容；`E2e` 档位会在发送前使用
    /// `codec` 将明文 `MessageContent` 封装为 typed encrypted placeholder。
    pub fn conversation_encryption(
        mut self,
        resolver: Arc<dyn ConversationEncryptionPolicyResolver>,
        codec: Arc<dyn ContentCodec>,
    ) -> Self {
        self.options.extensions.content_codecs.push(codec.clone());
        self.options
            .extensions
            .message_interceptors
            .push(Arc::new(ContentEncryptionInterceptor::new(resolver, codec)));
        self
    }

    /// Inject a host metrics exporter. The exporter is used only when
    /// `SdkConfig.enable_metrics` is true; diagnostics still keep an in-memory
    /// snapshot for platform SDKs.
    pub fn metrics_sink_arc(mut self, sink: Arc<dyn MetricsSink>) -> Self {
        self.options.metrics_sink = Some(sink);
        self
    }

    /// Register a namespaced extension for each account opened by this client.
    pub fn add_extension(mut self, extension: impl SdkExtension + 'static) -> Self {
        if let Err(error) = self.options.extensions.install(&extension) {
            self.options.builder_errors.push(error);
        }
        self
    }

    /// Assemble a client without authenticating or opening a link.
    pub fn build(self) -> Result<IMClient> {
        assemble(self.options).map(|inner| IMClient {
            runtime: ClientRuntime::from_inner(inner),
        })
    }
}

impl Default for IMClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/api/im_client_tests.rs"]
mod tests;

impl IMClient {
    /// 初始化运行环境与 SDK 配置快照。
    ///
    /// - 更新本地配置，不建立 IM 连接；配置稳定设备和 Core HTTP 后可恢复旧推送撤销；
    /// - 若传入 `sdkConfig.dataUrl`，会解析为数据根；未传则使用 SDK 默认系统数据目录；
    /// - 会确保数据根存在，登录时按用户自动创建 SQLite 与媒体缓存目录；
    /// - 后续 [`Self::login`] 会基于该配置构建实际存储与连接参数。
    pub async fn init(
        &self,
        environment: Option<String>,
        sdk_config: Option<SdkConfigOverlay>,
    ) -> Result<()> {
        self.runtime.initialize(environment, sdk_config).await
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
    pub async fn prepare(&self, user_id: &str, db: LoginDbKind) -> Result<()> {
        self.runtime.prepare_account(user_id, db).await
    }

    /// Prepares and subscribes to the exact account published by this call.
    #[doc(hidden)]
    pub async fn prepare_with_event_receiver(
        &self,
        user_id: &str,
        db: LoginDbKind,
    ) -> Result<crate::events::SharedEventReceiver> {
        self.runtime.prepare_account_events(user_id, db).await
    }

    /// 一步登录：[`Self::prepare`] + [`Self::connect`] 的组合，供不做预热的调用方使用。
    ///
    /// `before_connect` 在 `prepare` 后、建连前收到会话订阅与消息句柄。
    pub async fn login<F>(
        &self,
        user_id: &str,
        explicit_token: Option<&str>,
        db: LoginDbKind,
        before_connect: F,
    ) -> Result<ConnectedApis>
    where
        F: FnOnce(crate::events::SessionEvents, crate::api::MessageApi) + Send + 'static,
    {
        self.runtime
            .login_account(user_id, explicit_token, db, move |bus, snapshot| {
                before_connect(bus, crate::api::MessageApi::from_snapshot(&snapshot));
            })
            .await
            .map(|snapshot| ConnectedApis::from_snapshot(&snapshot))
    }

    /// 启动或恢复当前准备好的账号的链路，返回该账号的 API 快照。
    ///
    /// [`Self::disconnect`] 后可省略 token，继续使用当前会话凭据。
    /// 使用 [`Self::connection_status`] 跟踪链路就绪，认证成功后发件箱自动续发。
    pub fn connect(
        &self,
        user_id: &str,
        explicit_token: Option<&str>,
    ) -> impl std::future::Future<Output = Result<ConnectedApis>> + use<> {
        let client = self.clone();
        let generation = self.session_generation_snapshot();
        let user_id = user_id.to_owned();
        let token = explicit_token.map(str::to_owned);
        async move {
            client
                .runtime
                .connect_account(&user_id, token.as_deref(), generation)
                .await
                .map(|snapshot| ConnectedApis::from_snapshot(&snapshot))
        }
    }

    /// 主动停止链路及自动重连，直至再次调用 [`Self::connect`]。
    /// 当前账号、凭据、本地 API、事件订阅和离线发件箱继续可用。
    pub fn disconnect(&self) -> impl std::future::Future<Output = Result<()>> + use<> {
        let client = self.clone();
        let generation = self.session_generation_snapshot();
        async move { client.runtime.stop_link(generation).await }
    }

    /// 主动退出登录并清空 SDK 会话上下文。
    ///
    /// 该操作会断开链路、清除凭据并撤销当前账号的 API 句柄。
    /// 通过 [`Self::login`] 或 [`Self::prepare`] 后接 [`Self::connect`] 开启新会话。
    pub fn logout(&self) -> impl std::future::Future<Output = Result<()>> + use<> {
        let client = self.clone();
        let generation = self.session_generation_snapshot();
        async move { client.runtime.end_account(generation).await }
    }

    /// 反初始化 SDK 运行态。
    ///
    /// 与 [`Self::logout`] 的区别：`logout` 只结束当前用户会话并保留 `init` 配置；
    /// `uninit` 会在结束会话后清空环境、配置、数据根与宿主 HTTP 上下文，允许同一 client
    /// 以新的 `SdkConfigOverlay` 重新 [`Self::init`]。
    pub fn uninit(&self) -> impl std::future::Future<Output = Result<()>> + use<> {
        let client = self.clone();
        let generation = self.session_generation_snapshot();
        async move { client.runtime.uninitialize(generation).await }
    }

    /// Runtime health snapshot for diagnostics surfaces and platform SDKs.
    pub async fn runtime_health_snapshot(&self) -> RuntimeHealthSnapshot {
        self.runtime.collect_runtime_health().await
    }
}
