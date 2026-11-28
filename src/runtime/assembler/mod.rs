//! Device and account assembly.

use std::sync::Arc;

use tokio::sync::RwLock;

use crate::application::commands::ConversationCommandUseCase;
use crate::application::commands::notification::{
    NotificationHandlerRegistry, NotificationInboundPipeline,
};
use crate::application::commands::sync::tasks::conversation_summary_sync::ConversationSummarySync;
use crate::application::commands::{EventDeduper, MessageDeduper, PluginStateRefetch};
use crate::application::commands::{MessageMutationUseCase, MessageSendUseCase, SendDurability};
use crate::application::queries::ConversationViewAssembler;
use crate::application::queries::MessageViewAssembler;
use crate::domain::ReliableSendQueuePort;
use crate::domain::media::port::MediaServicePort;
use crate::domain::sync::port::SessionSyncRunner;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::EventBus;
use crate::extension::ExtensionRuntime;
use crate::extension::capability::{SdkCapabilityPlugin, SdkCapabilityRegistry};
use crate::extension::metrics::{MetricsRecorder, MetricsSink};
use crate::extension::middleware::MiddlewareChain;
use crate::extension::realtime::RealtimeHandlers;
use crate::extension::storage::StoreProvider;
use crate::infrastructure::platform::adapters::media::{MediaService, UploadOnlyMediaService};
pub(crate) use crate::infrastructure::protocol::Codec;
use crate::infrastructure::protocol::ProtobufCodec;
pub(crate) use crate::infrastructure::transport::{HttpClient, HttpRequestContext};
use crate::runtime::assembler::device_config::SdkConfig;
use crate::runtime::assembler::device_config::SocketTransport;
pub(crate) use crate::runtime::assembler::platform::RuntimeComponents;
use crate::runtime::extension::host::AppIdentity;
use crate::runtime::extension::host::capability::{CapabilityApi, TenantNotices};
use crate::runtime::presence::handle::PresenceApi;
use crate::runtime::session::CurrentUserIdStore;
use crate::runtime::session::{
    ConnectedApis, IMClientInner, conversation::ConversationApi, media::MediaApi,
    message::MessageApi, message_build::MessageBuildApi,
};
use crate::runtime::sync::tasks::{
    ConversationSettingsSyncTask, ConversationsSyncTask, KeyEventsSyncTask, MessagesSyncTask,
    ReadStatesSyncTask,
};
use crate::runtime::sync::{SyncProtocolAdapter, SyncRequestUseCase, SyncResponseHandler};
use crate::runtime::timeline::view::handle::ViewApi;
use crate::runtime::{SdkEngine, SdkEngineConfig};

pub(crate) mod account_config;
pub(crate) mod device_config;
mod event_bus;
mod extensions;
pub(crate) mod platform;

pub(crate) use extensions::ExtensionComponents;

pub(crate) struct AssemblyOptions {
    pub(crate) config: SdkConfig,
    pub(crate) stores: Option<StoreProvider>,
    pub(crate) runtime: Option<RuntimeComponents>,
    pub(crate) http_request_context: Option<Arc<HttpRequestContext>>,
    pub(crate) codec: Option<Arc<dyn Codec>>,
    pub(crate) extensions: ExtensionComponents,
    pub(crate) metrics_sink: Option<Arc<dyn MetricsSink>>,
    /// 共享的接入运行时（`IMClient::init` 建、各次登录复用）；没有时按配置在内存里建一个。
    pub(crate) connection: Option<Arc<crate::runtime::link::ConnectionRuntime>>,
    /// 链路状态机的初始网络可用性（登录重建引擎时沿用宿主此前报过的）。
    pub(crate) network_available: bool,
    pub(crate) environment: Option<String>,
    /// 宿主的插件界面资料槽（登录重建时沿用上一个会话的）；没有时新建一个空的。
    pub(crate) plugin_host: Option<Arc<crate::runtime::extension::host::PluginHostSlot>>,
    pub(crate) plugin_file_http: Option<HttpClient>,
    pub(crate) builder_errors: Vec<CoreSdkError>,
}

impl Default for AssemblyOptions {
    fn default() -> Self {
        Self {
            config: SdkConfig::default(),
            stores: None,
            runtime: None,
            http_request_context: None,
            codec: None,
            extensions: ExtensionComponents::default(),
            metrics_sink: None,
            connection: None,
            network_available: true,
            environment: None,
            plugin_host: None,
            plugin_file_http: None,
            builder_errors: Vec::new(),
        }
    }
}

/// 能力服务的 gRPC 入口（仅原生、仅开发模式）：开发端点的 Core API 主机上的 50110 端口。
///
/// 生产链路上能力相关的调用都走 Core HTTP（随接入点路由）；这条 gRPC 只是本地联调用的管理面，
/// 清单里没有它的入口，生产构建不给地址，调用会明确报配置错误。
fn development_capability_grpc_url(config: &SdkConfig) -> String {
    let Some(core_api) = config
        .endpoints
        .as_ref()
        .map(|endpoints| endpoints.base_url.as_str())
    else {
        return String::new();
    };
    if !core_api.starts_with("http://") {
        return String::new();
    }
    match flare_access_contract::ParsedUrl::parse(core_api) {
        Ok(parsed) => format!("{}://{}:50110", parsed.scheme(), parsed.host_str()),
        Err(_) => String::new(),
    }
}

pub(crate) fn assemble(mut options: AssemblyOptions) -> Result<IMClientInner> {
    if let Some(error) = options.builder_errors.first() {
        return Err(error.clone());
    }
    validate_extensions(&options.extensions)?;
    let extension_components = options.extensions.clone();
    let wired = assemble_engine(&mut options)?;
    let plugin_host = options.plugin_host.take().unwrap_or_default();
    if options.plugin_file_http.is_some() {
        plugin_host.set_file_http(options.plugin_file_http.take());
    }
    let tenant_id = options
        .config
        .tenant_id
        .clone()
        .map(crate::domain::config::model::defaults::normalize_tenant_id)
        .unwrap_or_else(|| "0".to_string());
    let http_request_context = options
        .http_request_context
        .take()
        .unwrap_or_else(|| Arc::new(HttpRequestContext::new()));
    let apis = assemble_session_apis(
        &mut options,
        &wired,
        &http_request_context,
        &plugin_host,
        tenant_id,
    )?;
    Ok(IMClientInner {
        environment: options.environment,
        configured_config: Some(options.config),
        connection: Some(wired.connection),
        engine: Some(wired.engine),
        apis: Some(apis),
        http_request_context: Some(http_request_context),
        plugin_host,
        notification_registry: Some(wired.notification_registry),
        extension_runtime: Some(wired.extension_runtime),
        extension_components,
        metrics: wired.metrics,
        ..Default::default()
    })
}

fn validate_extensions(extensions: &ExtensionComponents) -> Result<()> {
    let mut codecs = std::collections::HashSet::new();
    for codec in &extensions.content_codecs {
        if codec.content_type().trim().is_empty()
            || !codecs.insert((codec.namespace(), codec.content_type()))
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "duplicate or empty extension codec",
            ));
        }
    }
    let mut migrations = std::collections::HashSet::new();
    for migration in &extensions.extension_migrations {
        if migration.version() == 0
            || !migrations.insert((migration.namespace(), migration.version()))
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "duplicate or zero extension migration version",
            ));
        }
    }
    Ok(())
}

type EnginePorts = (
    StoreProvider,
    SocketTransport,
    Option<Arc<dyn MediaServicePort>>,
);

fn resolve_engine_ports(
    options: &mut AssemblyOptions,
    codec: &Arc<dyn Codec>,
) -> Result<EnginePorts> {
    let (stores, transport, runtime_media_service) = match options.runtime.take() {
        Some(RuntimeComponents {
            stores,
            transport,
            media_service,
            media_processor,
            media_uploader,
            ..
        }) => {
            let media_service = media_service.or_else(|| {
                media_uploader.map(|uploader| match media_processor {
                    Some(processor) => {
                        Arc::new(UploadOnlyMediaService::with_processor(uploader, processor))
                            as Arc<dyn MediaServicePort>
                    }
                    None => {
                        Arc::new(UploadOnlyMediaService::new(uploader)) as Arc<dyn MediaServicePort>
                    }
                })
            });
            (stores, transport, media_service)
        }
        None => {
            let stores = options.stores.take().ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::ConfigurationError, "StoreProvider is required")
            })?;
            let transport = SocketTransport::with_codec(options.config.clone(), codec.clone());
            (stores, transport, None)
        }
    };
    if stores.pending_send_reader.is_some()
        || stores.pending_send_writer.is_some()
        || stores.outgoing.is_some()
    {
        stores.require_reliable_outbox()?;
    }
    Ok((stores, transport, runtime_media_service))
}

type RuntimeHooks = (
    Arc<MiddlewareChain>,
    Arc<ExtensionRuntime>,
    Arc<NotificationHandlerRegistry>,
    Option<Arc<RealtimeHandlers>>,
);

fn assemble_hooks(contributions: &mut ExtensionComponents) -> RuntimeHooks {
    let mut chain = MiddlewareChain::new();
    for i in contributions.message_interceptors.drain(..) {
        chain.add_message_interceptor(i);
    }
    for i in contributions.event_interceptors.drain(..) {
        chain.add_event_interceptor(i);
    }
    let chain = Arc::new(chain);
    let extension_runtime = Arc::new(
        ExtensionRuntime::new(
            std::mem::take(&mut contributions.extension_lifecycles),
            std::mem::take(&mut contributions.profile_providers),
            std::mem::take(&mut contributions.conversation_projection_sources),
            std::mem::take(&mut contributions.content_codecs),
            std::mem::take(&mut contributions.extension_migrations),
        )
        .with_descriptors(std::mem::take(&mut contributions.extension_descriptors)),
    );
    if !extension_runtime.is_empty() {
        tracing::debug!(
            target = "flare_sdk.extension",
            lifecycles = extension_runtime.lifecycle_count(),
            profile_providers = extension_runtime.profile_provider_count(),
            conversation_projection_sources =
                extension_runtime.conversation_projection_source_count(),
            content_codecs = extension_runtime.content_codec_count(),
            migrations = extension_runtime.migration_count(),
            "SDK extension runtime installed"
        );
    }
    let notification_registry = Arc::new(
        NotificationHandlerRegistry::with_handlers(std::mem::take(
            &mut contributions.notification_handlers,
        ))
        .with_previews(std::mem::take(&mut contributions.notification_previews)),
    );
    let realtime_handlers = RealtimeHandlers::new(
        &crate::runtime::executor::PlatformTasks,
        std::mem::take(&mut contributions.realtime_handlers),
        extension_runtime.clone(),
    );
    let realtime_handlers = (!realtime_handlers.is_empty()).then(|| Arc::new(realtime_handlers));
    (
        chain,
        extension_runtime,
        notification_registry,
        realtime_handlers,
    )
}

struct EngineAssembly {
    engine: SdkEngine,
    connection: Arc<crate::runtime::link::ConnectionRuntime>,
    current_user_id: CurrentUserIdStore,
    sync_handler: Arc<SyncProtocolAdapter>,
    notification_registry: Arc<NotificationHandlerRegistry>,
    extension_runtime: Arc<ExtensionRuntime>,
    media_service: Option<Arc<dyn MediaServicePort>>,
    metrics: MetricsRecorder,
}

fn assemble_engine(options: &mut AssemblyOptions) -> Result<EngineAssembly> {
    let codec = options
        .codec
        .take()
        .unwrap_or_else(|| Arc::new(ProtobufCodec));
    let (stores, transport, media_service) = resolve_engine_ports(options, &codec)?;
    let connection = match options.connection.take() {
        Some(connection) => connection,
        None => {
            let cleartext = matches!(options.environment.as_deref(), Some("development" | "dev"));
            let endpoints = options
                .config
                .endpoints
                .clone()
                .map(|value| value.validate(cleartext))
                .transpose()?;
            Arc::new(crate::runtime::link::ConnectionRuntime::new(
                endpoints, cleartext,
            ))
        }
    };
    let sender = transport.sender();
    let (chain, extension_runtime, notification_registry, realtime_handlers) =
        assemble_hooks(&mut options.extensions);
    let resources = options.config.runtime_resources();
    let metrics = if options.config.enable_metrics {
        MetricsRecorder::enabled(options.metrics_sink.take())
    } else {
        MetricsRecorder::disabled()
    };
    let bus = EventBus::with_middleware_capacity_and_metrics(
        chain.clone(),
        resources.event_bus_capacity,
        metrics.clone(),
    );
    let event_deduper = EventDeduper::new(Some(resources.event_dedupe_capacity));
    let message_deduper = MessageDeduper::new(Some(resources.message_dedupe_capacity));
    let notification_pipeline = NotificationInboundPipeline::new(
        notification_registry.clone(),
        message_deduper.clone(),
        bus.clone(),
    );
    let init_msg_concurrency = resources.init_message_sync_concurrency as usize;
    let sync_handler: Arc<SyncProtocolAdapter> = Arc::new(SyncProtocolAdapter::new(
        sender.clone(),
        stores.clone(),
        bus.clone(),
        event_deduper.clone(),
        notification_pipeline.clone(),
        options.config.effective_device_id(),
        metrics.clone(),
    ));
    // 远端游标合并冲刷 worker：热路径入队即返回，去抖批量推送（advisory 数据不占 catch-up 延迟）。
    sync_handler.start_remote_cursor_flush_worker();

    let current_user_id: CurrentUserIdStore = Arc::new(RwLock::new(String::new()));
    let engine = SdkEngine::new(SdkEngineConfig {
        stores,
        chain,
        transport,
        current_user_id: current_user_id.clone(),
        codec,
        bus,
        sync_response_handler: Some(sync_handler.clone() as Arc<dyn SyncResponseHandler>),
        session_sync: Some(sync_handler.clone() as Arc<dyn SessionSyncRunner>),
        conversation_summary_sync: Some(sync_handler.clone() as Arc<dyn ConversationSummarySync>),
        event_deduper,
        message_deduper,
        notification_pipeline,
        ack_timeout_secs: options.config.ack_timeout_secs,
        ack_max_retries: options.config.ack_max_retries,
        ack_max_in_flight: options.config.ack_max_in_flight,
        metrics: metrics.clone(),
        connection: connection.clone(),
        network_available: options.network_available,
        device_id: options.config.effective_device_id(),
        locale: options.config.effective_locale(),
        realtime_handlers,
    });

    register_sync_tasks(
        &engine,
        &sync_handler,
        init_msg_concurrency,
        &mut options.extensions,
    );
    Ok(EngineAssembly {
        engine,
        connection,
        current_user_id,
        sync_handler,
        notification_registry,
        extension_runtime,
        media_service,
        metrics,
    })
}

fn register_sync_tasks(
    engine: &SdkEngine,
    sync_handler: &Arc<SyncProtocolAdapter>,
    init_msg_concurrency: usize,
    contributions: &mut ExtensionComponents,
) {
    // 注入应用层同步任务（构造时传入 SyncProtocolAdapter，execute 内自行调用，与用户扩展一致）
    engine
        .sync_manager()
        .register_task_arc(Arc::new(ConversationsSyncTask::new(sync_handler.clone())));
    engine
        .sync_manager()
        .register_task_arc(Arc::new(MessagesSyncTask::with_max_sync_concurrency(
            sync_handler.clone(),
            init_msg_concurrency,
            engine.sync_manager().attention(),
        )));
    engine
        .sync_manager()
        .register_task_arc(Arc::new(KeyEventsSyncTask::new(sync_handler.clone())));
    engine
        .sync_manager()
        .register_task_arc(Arc::new(ReadStatesSyncTask::new(sync_handler.clone())));
    engine
        .sync_manager()
        .register_task_arc(Arc::new(ConversationSettingsSyncTask::new(
            sync_handler.clone(),
        )));
    for task in contributions.sync_tasks.drain(..) {
        engine.sync_manager().register_task_arc(task);
    }
    for domain in contributions.sync_domains.drain(..) {
        engine.sync_manager().register_domain(domain);
    }
}

fn assemble_session_apis(
    options: &mut AssemblyOptions,
    wired: &EngineAssembly,
    http_request_context: &Arc<HttpRequestContext>,
    plugin_host: &Arc<crate::runtime::extension::host::PluginHostSlot>,
    tenant_id: String,
) -> Result<ConnectedApis> {
    let engine = &wired.engine;
    let current_user_id = wired.current_user_id.clone();
    let sender = engine.sender().clone();
    let store_ref = engine.stores();
    let chain_ref = engine.middleware_chain();
    let profile_reader = store_ref.user_profiles_or_memory();
    let reliable_queue: Option<Arc<dyn ReliableSendQueuePort>> = engine
        .reliable_queue()
        .map(|queue| -> Arc<dyn ReliableSendQueuePort> { queue });
    wired
        .sync_handler
        .set_reliable_queue(reliable_queue.clone());
    let bus = engine.bus().clone();
    let core_http = account_http(&options.config, wired, http_request_context);
    let media_service = assemble_media(wired, &core_http, http_request_context);
    let outbox = reliable_queue.zip(store_ref.outgoing.as_ref().map(|store| {
        if store.survives_restart() {
            SendDurability::Durable
        } else {
            SendDurability::Volatile
        }
    }));
    let message_send_use_case = Arc::new(MessageSendUseCase::new(
        &crate::runtime::executor::PlatformClock,
            <crate::runtime::executor::PlatformClock as crate::domain::message::port::MessageIdentity>::next_client_id,
        &crate::runtime::executor::PlatformTasks,
        &crate::infrastructure::platform::adapters::media::probe::PlatformMediaProbe,
        store_ref.messages.clone(),
        store_ref.conversations.clone(),
        chain_ref,
        current_user_id.clone(),
        outbox,
        media_service.clone(),
        bus.clone(),
    ));
    let message_mutation_use_case = Arc::new(MessageMutationUseCase::new(
        &crate::runtime::executor::PlatformClock,
        sender,
        store_ref.messages.clone(),
        store_ref.conversations.clone(),
        current_user_id.clone(),
        options.config.effective_device_id(),
        Some(bus.clone()),
    ));
    let read_summaries = crate::application::commands::ReadSummaryService::new(
        &crate::runtime::executor::PlatformClock,
        &crate::runtime::executor::PlatformTasks,
        Arc::new(
            crate::infrastructure::transport::http::read_receipt_api::HttpReadReceiptTransport::new(
                core_http.clone(),
            ),
        ),
        bus.clone(),
        current_user_id.clone(),
    );
    let message_view_assembler = Arc::new(
        MessageViewAssembler::new(store_ref.messages.clone(), profile_reader.clone())
            .with_read_summaries(read_summaries.clone())
            .with_member_names(store_ref.conversations.clone()),
    );
    let media_api = Arc::new(
        MediaApi::from_session_handler(media_service, current_user_id.clone())
            .with_messages(message_view_assembler.clone()),
    );
    let capability_api = assemble_capability_api(
        &options.config,
        wired,
        plugin_host,
        http_request_context,
        core_http.clone(),
        &media_api,
        &tenant_id,
    );
    let presence_api = Arc::new(PresenceApi::new(
        core_http.clone(),
        current_user_id.clone(),
        options.config.effective_device_id(),
        tenant_id,
        bus.clone(),
    ));
    engine.set_tenant_notices(Arc::new(TenantNotices::new(
        capability_api.as_ref().clone(),
        bus.clone(),
    )));
    let capability_registry =
        register_capability_plugins(options.extensions.capability_plugins.drain(..))?;
    let message_build_api = Arc::new(
        MessageBuildApi::new(
            current_user_id.clone(),
            store_ref.conversations.clone(),
            profile_reader.clone(),
        )
        .with_plugin_cards(capability_api.clone()),
    );
    let (conversation_api, view_api) =
        assemble_conversation_views(wired, profile_reader, message_view_assembler.clone());
    Ok(ConnectedApis {
        session_generation: 0,
        current_user_id: current_user_id.clone(),
        message_api: MessageApi::new(
            message_send_use_case,
            message_mutation_use_case,
            message_view_assembler,
            current_user_id,
        )
        .with_plugin_cards(capability_api.clone())
        .with_read_receipts(read_summaries)
        .with_forward_builder(message_build_api.clone()),
        media_api,
        capability_api,
        presence_api,
        capability_registry,
        message_build_api,
        conversation_api,
        view_api,
    })
}

fn account_http(
    config: &SdkConfig,
    wired: &EngineAssembly,
    context: &Arc<HttpRequestContext>,
) -> HttpClient {
    use crate::infrastructure::transport::http::router::CoreHttpService;

    let router = wired.connection.http_router(CoreHttpService::CoreApi);
    #[cfg(not(target_arch = "wasm32"))]
    let client = HttpClient::routed(router, Arc::clone(context), config.core_tls_config());
    #[cfg(target_arch = "wasm32")]
    let client = {
        let _ = config;
        HttpClient::routed(router, Arc::clone(context))
            .with_local_tasks(crate::runtime::executor::spawn_background)
    };
    client.with_core_bearer()
}

fn assemble_media(
    wired: &EngineAssembly,
    core_http: &HttpClient,
    http_request_context: &Arc<HttpRequestContext>,
) -> Arc<dyn MediaServicePort> {
    let store_ref = wired.engine.stores();
    let media_http_client = core_http
        .for_media()
        .with_request_context(Arc::clone(http_request_context))
        .with_core_bearer();
    let default_media_service: Arc<dyn MediaServicePort> = Arc::new(MediaService::new(
        media_http_client,
        wired.current_user_id.clone(),
        store_ref.upload_manifest_store.clone(),
        store_ref.media_cache_store.clone(),
        store_ref.media_cache_admin.clone(),
        store_ref.user_file_download_store.clone(),
    ));
    wired.media_service.clone().unwrap_or(default_media_service)
}

fn register_capability_plugins(
    plugins: impl IntoIterator<Item = Arc<dyn SdkCapabilityPlugin>>,
) -> Result<Arc<SdkCapabilityRegistry>> {
    let capability_registry = Arc::new(SdkCapabilityRegistry::new());
    for plugin in plugins {
        let plugin_id = plugin.plugin_id();
        let register_result = capability_registry.register(plugin);
        if let Err(err) = register_result {
            tracing::warn!(
                target = "flare_sdk.capability",
                plugin_id = plugin_id,
                error = %err,
                "capability plugin registration rejected"
            );
            return Err(err);
        }
    }
    Ok(capability_registry)
}

fn assemble_conversation_views(
    wired: &EngineAssembly,
    profile_reader: Arc<dyn crate::domain::UserReader>,
    message_view_assembler: Arc<MessageViewAssembler>,
) -> (ConversationApi, Arc<ViewApi>) {
    let engine = &wired.engine;
    let store_ref = engine.stores();
    let current_user_id = &wired.current_user_id;
    let bus = engine.bus();
    let conversation_command_use_case = Arc::new(
        ConversationCommandUseCase::new(
            &crate::runtime::executor::PlatformClock,
            store_ref.conversations.clone(),
            current_user_id.clone(),
            Some(wired.sync_handler.clone()),
            Some(store_ref.cursors.clone()),
        )
        .with_message_store(store_ref.messages.clone())
        .with_timeline_coverage(store_ref.timeline_coverage.clone()),
    );
    let conversation_view_assembler = Arc::new(
        ConversationViewAssembler::new(store_ref.conversations.clone(), profile_reader)
            .with_message_reader(store_ref.messages.clone())
            .with_current_user(current_user_id.clone()),
    );

    let conversation_api = ConversationApi::new(
        conversation_command_use_case,
        conversation_view_assembler,
        message_view_assembler,
        store_ref.timeline_coverage.clone(),
        bus.clone(),
        current_user_id.clone(),
    );
    let view_api = Arc::new(ViewApi::new(
        conversation_api.clone(),
        Some(wired.sync_handler.clone()),
        bus.clone(),
        engine.sync_manager().attention(),
    ));

    (conversation_api, view_api)
}

fn assemble_capability_api(
    config: &SdkConfig,
    wired: &EngineAssembly,
    plugin_host: &Arc<crate::runtime::extension::host::PluginHostSlot>,
    http_request_context: &Arc<HttpRequestContext>,
    core_http: HttpClient,
    media_api: &Arc<MediaApi>,
    tenant_id: &str,
) -> Arc<CapabilityApi> {
    let current_user_id = &wired.current_user_id;
    let store_ref = wired.engine.stores();
    let bus = wired.engine.bus();
    let plugin_state_lookup = Arc::new(SyncRequestUseCase::new(
        wired.engine.sender().clone(),
        config.effective_device_id(),
    ));
    Arc::new(
        CapabilityApi::new(
            development_capability_grpc_url(config),
            Arc::clone(current_user_id),
            tenant_id,
            Arc::clone(http_request_context),
        )
        .with_http_transport(core_http)
        .with_server_clock(wired.engine.server_clock().clone())
        .with_plugin_host(
            Arc::clone(plugin_host),
            AppIdentity {
                build: config.app.build,
                distribution: config.effective_distribution(),
            },
        )
        .with_plugin_command_store(store_ref.plugin_commands.clone())
        .with_plugin_consent_store(store_ref.plugin_consents.clone())
        .with_plugin_bundle_storage(store_ref.plugin_bundle_storage.clone())
        .with_bundle_media(Arc::clone(media_api))
        .with_bundle_people(
            store_ref.user_profiles_or_memory(),
            store_ref.conversation_participants.clone(),
        )
        .with_message_state(store_ref.messages.clone(), bus.clone())
        .with_plugin_state_refetch(Arc::new(PluginStateRefetch::new(
            &crate::runtime::executor::PlatformTasks,
            plugin_state_lookup,
            store_ref.messages.clone(),
            bus.clone(),
            current_user_id.clone(),
        )))
        // Last: the viewer-layer driver dispatches through a clone of the API built so far.
        .with_viewer_state(Arc::clone(current_user_id)),
    )
}

pub(crate) fn connect_platform() -> String {
    crate::infrastructure::transport::socket::socket_client::connect_device_platform()
        .as_str()
        .to_owned()
}
