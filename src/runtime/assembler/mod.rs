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
use crate::application::commands::{
    conversation::operations::ConversationCommands, message::operations::MessageCommands,
};
use crate::application::queries::ConversationViewAssembler;
use crate::application::queries::MessageViewAssembler;
use crate::application::queries::{
    TimelineReader, conversation::reads::ConversationQueries, message::message_view::MessageQueries,
};
use crate::domain::ReliableSendQueuePort;
use crate::domain::media::port::MediaServiceAdapter;
use crate::domain::sync::port::SessionSyncRunner;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::EventBus;
use crate::extension::ExtensionRuntime;
use crate::extension::capability::{SdkCapabilityPlugin, SdkCapabilityRegistry};
use crate::extension::metrics::{MetricsRecorder, MetricsSink};
use crate::extension::middleware::MiddlewareChain;
use crate::extension::realtime::RealtimeHandlers;
use crate::extension::storage::StoreProvider;
use crate::infrastructure::platform::media::MediaService;
use crate::infrastructure::transport::socket::SyncSocket;
pub(crate) use crate::infrastructure::transport::{HttpClient, HttpRequestContext};
use crate::runtime::assembler::device_config::SdkConfig;
use crate::runtime::assembler::device_config::SocketTransport;
use crate::runtime::assembler::platform::MediaAdapter;
use crate::runtime::extension::host::AppIdentity;
use crate::runtime::extension::host::capability::{AppNotices, CapabilityApi};
use crate::runtime::presence::handle::PresenceApi;
use crate::runtime::session::CurrentUserIdStore;
use crate::runtime::session::{AccountSnapshot, IMClientInner, MessageDraft, account_operation};
use crate::runtime::sync::SyncProtocolAdapter;
use crate::runtime::sync::tasks::{
    ConversationSettingsSyncTask, ConversationsSyncTask, KeyEventsSyncTask, MessagesSyncTask,
    ReadStatesSyncTask,
};
use crate::runtime::timeline::view::TimelineReads;
use crate::runtime::timeline::view::handle::ViewApi;
use crate::runtime::{SdkEngine, SdkEngineConfig};

pub(crate) mod account_config;
pub(crate) mod device_config;
mod event_bus;
mod extensions;
pub(crate) mod platform;
pub(crate) mod storage;

pub(crate) use extensions::ExtensionComponents;

pub(crate) struct AssemblyOptions {
    pub(crate) config: SdkConfig,
    pub(crate) stores: Option<StoreProvider>,
    pub(crate) http_request_context: Option<Arc<HttpRequestContext>>,
    pub(crate) extensions: ExtensionComponents,
    pub(crate) metrics_sink: Option<Arc<dyn MetricsSink>>,
    /// 共享的接入运行时（`ClientRuntime::init` 建、各次登录复用）；没有时按配置在内存里建一个。
    pub(crate) connection: Option<Arc<crate::runtime::link::ConnectionRuntime>>,
    /// 链路状态机的初始网络可用性（登录重建引擎时沿用宿主此前报过的）。
    pub(crate) network_available: bool,
    pub(crate) environment: Option<String>,
    /// 宿主的插件界面资料槽（登录重建时沿用上一个会话的）；没有时新建一个空的。
    pub(crate) plugin_host: Option<Arc<crate::runtime::extension::host::PluginHostSlot>>,
    /// 宿主装的图片转码（Web 页面用浏览器编解码）；原生不装时用内置的。
    pub(crate) media_transcoder: Option<Arc<dyn crate::domain::media::port::MediaTranscoder>>,
    pub(crate) builder_errors: Vec<CoreSdkError>,
}

impl Default for AssemblyOptions {
    fn default() -> Self {
        Self {
            config: SdkConfig::default(),
            stores: None,
            http_request_context: None,
            extensions: ExtensionComponents::default(),
            metrics_sink: None,
            connection: None,
            network_available: true,
            environment: None,
            plugin_host: None,
            media_transcoder: None,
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
    match flare_im_core_protocol::access::ParsedUrl::parse(core_api) {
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
    let app_id = options
        .config
        .app_id
        .clone()
        .map(crate::domain::config::model::defaults::normalize_app_id)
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
        app_id,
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
    Option<Arc<dyn MediaServiceAdapter>>,
);

fn resolve_engine_ports(options: &mut AssemblyOptions) -> Result<EnginePorts> {
    let mut stores = options.stores.take().ok_or_else(|| {
        CoreSdkError::localized(ErrorCode::ConfigurationError, "StoreProvider is required")
    })?;
    if stores.pending_send_reader.is_some()
        || stores.pending_send_writer.is_some()
        || stores.outgoing.is_some()
    {
        stores.require_reliable_outbox()?;
    }
    if stores.user_profiles_reader.is_none() && stores.user_profiles_writer.is_none() {
        let profiles = Arc::new(crate::infrastructure::persistence::MemoryUserProfileStore::new());
        stores.user_profiles_reader = Some(profiles.clone());
        stores.user_profiles_writer = Some(profiles);
    }
    let transport = SocketTransport::new(options.config.clone());
    let media_service = options
        .extensions
        .media_adapter
        .take()
        .map(MediaAdapter::into_service);
    Ok((stores, transport, media_service))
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
    media_service: Option<Arc<dyn MediaServiceAdapter>>,
    media_transcoder: Option<Arc<dyn crate::domain::media::port::MediaTranscoder>>,
    metrics: MetricsRecorder,
}

fn assemble_engine(options: &mut AssemblyOptions) -> Result<EngineAssembly> {
    let (stores, transport, media_service) = resolve_engine_ports(options)?;
    let connection = match options.connection.take() {
        Some(connection) => connection,
        None => Arc::new(crate::runtime::link::ConnectionRuntime::from_config(
            &options.config,
            options.environment.as_deref(),
        )?),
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
        bus,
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
        media_transcoder: options.media_transcoder.take(),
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
    app_id: String,
) -> Result<AccountSnapshot> {
    let engine = &wired.engine;
    let current_user_id = wired.current_user_id.clone();
    let store_ref = engine.stores();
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
    let message_send_use_case =
        assemble_message_send(wired, reliable_queue.clone(), media_service.clone());
    if let Some(queue) = engine.reliable_queue() {
        queue.bind_uploads(&message_send_use_case)?;
    }
    let message_mutation_use_case = assemble_message_mutation(wired, &options.config, &core_http);
    let read_summaries = crate::runtime::conversation::read_summaries::ReadSummaryService::new(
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
    // Bundle media reads need no message save plan. Attach that plan only to
    // the public media handle, so the catalog and message views stay acyclic.
    let media = crate::runtime::media::operations(
        media_service.clone(),
        account_operation(current_user_id.clone(), "media", None),
    );
    #[cfg(target_arch = "wasm32")]
    let media = media.with_copy_image_account(store_ref.copy_image_account.clone());
    let capability_api = assemble_capability_api(
        &options.config,
        wired,
        plugin_host,
        http_request_context,
        core_http.clone(),
        Arc::new(media.clone()),
        &app_id,
    );
    let message_view_assembler = Arc::new(
        MessageViewAssembler::new(store_ref.messages.clone(), profile_reader.clone())
            .with_card_previews(capability_api.clone(), current_user_id.clone())
            .with_read_summaries(read_summaries.clone())
            .with_member_names(store_ref.conversations.clone())
            .with_media_cache(store_ref.media_cache_store.clone()),
    );
    let media = Arc::new(
        media
            .with_messages(message_view_assembler.clone())
            .with_transcoder(account_media_transcoder(wired))
            .with_outbox(reliable_queue),
    );
    let presence_api = Arc::new(PresenceApi::new(
        core_http.clone(),
        current_user_id.clone(),
        options.config.effective_device_id(),
        app_id,
        bus.clone(),
    ));
    engine.set_app_notices(Arc::new(AppNotices::new(
        capability_api.as_ref().clone(),
        bus.clone(),
    )));
    let capability_registry =
        register_capability_plugins(options.extensions.capability_plugins.drain(..))?;
    let message_build =
        assemble_message_draft(wired, profile_reader.clone(), capability_api.clone());
    let (conversation_commands, conversation_queries, view_api) = assemble_conversation_views(
        wired,
        profile_reader,
        capability_api.clone(),
        message_view_assembler.clone(),
        read_summaries.clone(),
        media_service,
    );
    let message = account_operation(current_user_id.clone(), "message", None);
    Ok(AccountSnapshot {
        session_generation: 0,
        current_user_id,
        message_commands: MessageCommands::new(
            message_send_use_case,
            message_mutation_use_case,
            message.clone(),
            crate::infrastructure::protocol::wire::content::CONTENT_ENCODER,
        )
        .with_read_receipts(read_summaries),
        message_queries: MessageQueries::new(
            message_view_assembler,
            message,
            store_ref.cursors.clone(),
        )
        .with_plugin_cards(capability_api.clone()),
        media,
        capability_api,
        presence_api,
        capability_registry,
        message_build,
        conversation_commands,
        conversation_queries,
        view_api,
    })
}

fn assemble_message_draft(
    wired: &EngineAssembly,
    profiles: Arc<dyn crate::domain::UserReader>,
    cards: Arc<dyn crate::domain::message::port::ForwardableCards>,
) -> Arc<MessageDraft> {
    Arc::new(
        MessageDraft::new(
            account_operation(wired.current_user_id.clone(), "message builder", None),
            wired.engine.stores().conversations.clone(),
            profiles,
            crate::infrastructure::protocol::wire::content::build_draft::<
                crate::runtime::executor::PlatformClock,
            >,
        )
        .with_forwardable_cards(cards),
    )
}

fn assemble_message_mutation(
    wired: &EngineAssembly,
    config: &SdkConfig,
    core_http: &HttpClient,
) -> Arc<MessageMutationUseCase> {
    let engine = &wired.engine;
    let store_ref = engine.stores();
    Arc::new(
        MessageMutationUseCase::new(
            &crate::runtime::executor::PlatformClock,
            engine.sender().clone(),
            engine.message_actions(),
            Arc::new(core_http.clone()),
            store_ref.messages.clone(),
            store_ref.conversations.clone(),
            wired.current_user_id.clone(),
            config.effective_device_id(),
            Some(engine.bus().clone()),
        )
        .with_media_cache_invalidation(store_ref.media_cache_invalidation.clone()),
    )
}

fn assemble_message_send(
    wired: &EngineAssembly,
    reliable_queue: Option<Arc<dyn ReliableSendQueuePort>>,
    media_service: Arc<dyn MediaServiceAdapter>,
) -> Arc<MessageSendUseCase> {
    let store_ref = wired.engine.stores();
    let chain_ref = wired.engine.middleware_chain();
    let bus = wired.engine.bus();
    let current_user_id = &wired.current_user_id;
    let outbox = reliable_queue.zip(store_ref.outgoing.as_ref().map(|store| {
        if store.survives_restart() {
            SendDurability::Durable
        } else {
            SendDurability::Volatile
        }
    }));
    let send = MessageSendUseCase::new(
        &crate::runtime::executor::PlatformClock,
            <crate::runtime::executor::PlatformClock as crate::domain::message::port::MessageIdentity>::next_client_id,
        Arc::new(crate::runtime::media::upload_progress::ProgressWorker(bus.clone())),
        platform::prepare_local_media_preview,
        crate::infrastructure::protocol::wire::outbound::validate_outbound_message,
        store_ref.messages.clone(),
        store_ref.conversations.clone(),
        chain_ref,
        current_user_id.clone(),
        outbox,
        media_service,
        bus.clone(),
    );
    Arc::new(send.with_transcoder(account_media_transcoder(wired)))
}

fn account_media_transcoder(
    wired: &EngineAssembly,
) -> Option<Arc<dyn crate::domain::media::port::MediaTranscoder>> {
    let transcoder = wired.media_transcoder.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let transcoder = transcoder.or_else(|| {
        Some(Arc::new(crate::runtime::media::transcoder::BlockingImageTranscoder) as Arc<_>)
    });
    transcoder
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
) -> Arc<dyn MediaServiceAdapter> {
    let store_ref = wired.engine.stores();
    let media_http_client = core_http
        .for_media()
        .with_request_context(Arc::clone(http_request_context))
        .with_core_bearer();
    let default_media_service: Arc<dyn MediaServiceAdapter> = Arc::new(MediaService::new(
        #[cfg(not(target_arch = "wasm32"))]
        crate::runtime::executor::try_spawn_native_task,
        media_http_client,
        wired.current_user_id.clone(),
        store_ref.upload_manifest_store.clone(),
        store_ref.media_cache_store.clone(),
        store_ref.media_cache_admin.clone(),
        store_ref.user_file_download_store.clone(),
        #[cfg(target_arch = "wasm32")]
        store_ref.sent_picture_cache.clone(),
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
    card_previews: Arc<dyn crate::domain::conversation::port::store::CardPreviews>,
    message_view_assembler: Arc<MessageViewAssembler>,
    read_summaries: Arc<crate::runtime::conversation::read_summaries::ReadSummaryService>,
    media_service: Arc<dyn MediaServiceAdapter>,
) -> (ConversationCommands, ConversationQueries, Arc<ViewApi>) {
    let engine = &wired.engine;
    let store_ref = engine.stores();
    // Window prefetch fills the media cache; an account without one has nothing to fill.
    let prefetch_media = store_ref
        .media_cache_store
        .is_some()
        .then_some(media_service);
    let current_user_id = &wired.current_user_id;
    let bus = engine.bus();
    let conversation_command_use_case = Arc::new(
        ConversationCommandUseCase::new(
            &crate::runtime::executor::PlatformClock,
            store_ref.conversations.clone(),
            current_user_id.clone(),
            Some(wired.sync_handler.clone()),
            Some(store_ref.cursors.clone()),
            &crate::runtime::executor::PlatformTasks,
        )
        .with_message_store(store_ref.messages.clone())
        .with_timeline_coverage(store_ref.timeline_coverage.clone()),
    );
    let conversation_view_assembler = Arc::new(
        ConversationViewAssembler::new(store_ref.conversations.clone(), profile_reader)
            .with_message_reader(store_ref.messages.clone())
            .with_card_previews(card_previews)
            .with_current_user(current_user_id.clone())
            .with_media_cache(store_ref.media_cache_store.clone()),
    );

    let timeline = Arc::new(TimelineReader::new(
        conversation_view_assembler.clone(),
        message_view_assembler,
        store_ref.timeline_coverage.clone(),
        store_ref.cursors.clone(),
    ));
    let session = account_operation(current_user_id.clone(), "conversation", None);
    let commands = ConversationCommands::new(
        conversation_command_use_case,
        conversation_view_assembler.clone(),
        bus.clone(),
        session.clone(),
    );
    let queries = ConversationQueries::new(conversation_view_assembler, timeline.clone(), session);
    let view_api = Arc::new(ViewApi::from_reads(
        TimelineReads::new(timeline, queries.session_guard.clone())
            .with_read_summaries(read_summaries),
        Some(wired.sync_handler.clone()),
        bus.clone(),
        engine.sync_manager().attention(),
        prefetch_media,
    ));

    (commands, queries, view_api)
}

fn assemble_capability_api(
    config: &SdkConfig,
    wired: &EngineAssembly,
    plugin_host: &Arc<crate::runtime::extension::host::PluginHostSlot>,
    http_request_context: &Arc<HttpRequestContext>,
    core_http: HttpClient,
    media: Arc<crate::application::commands::media::operations::MediaOperations>,
    app_id: &str,
) -> Arc<CapabilityApi> {
    let current_user_id = &wired.current_user_id;
    let store_ref = wired.engine.stores();
    let bus = wired.engine.bus();
    let plugin_state_lookup = Arc::new(SyncSocket::new(
        wired.engine.sender().clone(),
        config.effective_device_id(),
    ));
    Arc::new(
        CapabilityApi::new(
            development_capability_grpc_url(config),
            Arc::clone(current_user_id),
            app_id,
            Arc::clone(http_request_context),
        )
        .with_http_transport(core_http)
        .with_link_status(wired.engine.link().status_snapshot())
        .with_server_clock(wired.engine.server_clock().clone())
        .with_plugin_host(
            Arc::clone(plugin_host),
            AppIdentity {
                build: config.app.build,
                distribution: config.effective_distribution(),
            },
        )
        .with_catalog_records(store_ref.extension_records.clone())
        .with_plugin_command_store(store_ref.plugin_commands.clone())
        .with_plugin_consent_store(store_ref.plugin_consents.clone())
        .with_plugin_bundle_storage(store_ref.plugin_bundle_storage.clone())
        .with_bundle_media(media)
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
        .with_card_previews(store_ref.conversations.clone(), Arc::clone(current_user_id))
        // Last: the viewer-layer driver dispatches through a clone of the API built so far.
        .with_viewer_state(Arc::clone(current_user_id)),
    )
}

pub(crate) fn connect_platform() -> String {
    crate::infrastructure::transport::socket::socket_client::connect_device_platform()
        .as_str()
        .to_owned()
}

// Published typed content construction is adapted to Engine commands at the API boundary.
pub use crate::infrastructure::protocol::wire::content::builder::{BuiltContent, ContentBuilder};
pub(crate) use crate::infrastructure::protocol::wire::content::{
    MessageBuilderFor, MessageBuilderServiceFor, image_info_from_wire,
};
