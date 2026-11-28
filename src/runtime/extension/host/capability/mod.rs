//! 能力扩展 gRPC API（`flare.capability.v1.CapabilityService`）。
//!
//! 直连 `flare-capability` 或与接入网关转发的同一 gRPC 服务；生产环境通常经网关暴露，URI 指向网关后端。

use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use flare_grpc_proto::capability::DispatchCapabilityRequest;
#[cfg(not(target_arch = "wasm32"))]
use flare_grpc_proto::capability::capability_service_client::CapabilityServiceClient;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::Mutex;
use tokio::sync::RwLock;
#[cfg(not(target_arch = "wasm32"))]
use tonic::metadata::MetadataValue;
#[cfg(not(target_arch = "wasm32"))]
use tonic::transport::{Channel, Endpoint};

use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::CapabilityDispatchResult;
use crate::infrastructure::transport::http::http_client::HttpRequestContext;
use crate::infrastructure::transport::http::{HttpApiResponse, HttpClient, unwrap_api_response};
use crate::runtime::session::guard::SessionGuard;

/// The future of a plugin call the bindings await (not `Send` in the
/// browser, where the storage futures are not).
#[cfg(not(target_arch = "wasm32"))]
pub type PluginCallFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send + 'a>>;
#[cfg(target_arch = "wasm32")]
pub type PluginCallFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + 'a>>;

#[path = "capability_consent.rs"]
mod consent;
#[path = "capability_entry_availability.rs"]
mod entry_availability;
pub use consent::manifest_major;
#[path = "capability_file_upload.rs"]
mod file_upload;
#[path = "capability_host_profile.rs"]
pub(crate) mod host_profile;
#[path = "capability_native.rs"]
pub(crate) mod native;
pub use crate::application::commands::extension::capability_host::{
    CapabilityConsentPrompt, CapabilityHostAnswer, CapturedFile, ConfirmationDriver,
    ConfirmationExchange, ConfirmationStep, ConsentDecision, DocumentCapturePrompt, FilePickPrompt,
    LocationFix, LocationPrompt, PaymentConfirmationError, PaymentConfirmationPrompt,
    PaymentSettled, PluginCapabilityHost,
};
pub use crate::runtime::extension::host::CapabilityHostRequests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_native_tests.rs"]
mod native_tests;
#[path = "capability_page.rs"]
mod page;
pub use file_upload::{PluginFileUploadPage, PluginFileUploadRequest};
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_page_tests.rs"]
mod page_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_platform_v2_tests.rs"]
mod platform_v2_tests;
#[path = "plugin_bundle.rs"]
mod plugin_bundle;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/plugin_bundle_tests.rs"]
mod plugin_bundle_tests;
#[path = "capability_tenant_notices.rs"]
mod tenant_notices;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_ui_tests.rs"]
mod ui_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_ui_v2_tests.rs"]
mod ui_v2_tests;
pub(crate) use tenant_notices::TenantNotices;
#[path = "capability_viewer.rs"]
mod viewer;

#[derive(Clone)]
pub struct CapabilityApi {
    pub(super) plugin_commands:
        Option<Arc<dyn crate::extension::capability::port::PluginCommandStore>>,
    /// The viewer's consents to plugins using host capabilities
    /// ([`consent`]); in memory until the user store gives one.
    plugin_consents: Arc<dyn crate::extension::capability::port::PluginConsentStore>,
    /// What web bundles keep through the bridge (`storage.*`); in memory
    /// until the user store gives one.
    plugin_bundle_storage: Arc<dyn crate::extension::capability::port::PluginBundleStorage>,
    /// Who `people.resolve` may name: local profiles, and the members of the
    /// page's conversation when it has one.
    bundle_people: Option<crate::runtime::extension::bundle::BundlePeople>,
    /// Where `media.read` reads a plugin's private file: the same path hosts
    /// read image blocks' files with (`resolve_media_access`).
    bundle_media: Option<Arc<crate::runtime::session::media::MediaApi>>,
    /// Local message store and bus for plugin card state (`messageId` requests).
    messages: Option<Arc<dyn crate::domain::MessageStore>>,
    bus: Option<crate::events::EventBus>,
    /// Background read of a presented card's shared layer when its message has none.
    plugin_state_refetch: Option<Arc<crate::application::commands::PluginStateRefetch>>,
    /// Background reads of presented cards' viewer layers (`viewerState`).
    viewer_state: Option<Arc<viewer::ViewerStateDriver>>,
    catalog_flight: Arc<crate::runtime::extension::host::CatalogFlight>,
    /// The host's plugin UI profile, shared with the client across sessions:
    /// the vocabulary catalogs are read with, the descriptor sent with every
    /// catalog read and the native allowlist of every action.
    plugin_host: Arc<crate::runtime::extension::host::PluginHostSlot>,
    /// The application build and distribution the descriptor carries.
    app_identity: crate::runtime::extension::host::AppIdentity,
    /// Recent answers of composer entries' availability queries.
    entry_availability: Arc<entry_availability::EntryAvailability>,
    /// The server clock estimate: a catalog's `validUntilMs` is the server's clock.
    server_clock: crate::runtime::link::server_clock::ServerClock,
    http: Option<HttpClient>,
    pub(super) session_guard: SessionGuard,
    #[cfg(not(target_arch = "wasm32"))]
    endpoint: String,
    #[cfg(not(target_arch = "wasm32"))]
    channel: Arc<Mutex<Option<Channel>>>,
    #[cfg(not(target_arch = "wasm32"))]
    current_user_id: Arc<RwLock<String>>,
    pub(super) default_tenant_id: String,
    #[cfg(not(target_arch = "wasm32"))]
    http_request_context: Arc<HttpRequestContext>,
}

mod catalog;
mod presentation;

impl CapabilityApi {
    pub(crate) fn for_session(mut self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        self.session_guard.bind(watch);
        self
    }

    pub(crate) fn new(
        grpc_endpoint: impl Into<String>,
        current_user_id: Arc<RwLock<String>>,
        default_tenant_id: impl Into<String>,
        http_request_context: Arc<HttpRequestContext>,
    ) -> Self {
        #[cfg(target_arch = "wasm32")]
        let _ = (grpc_endpoint.into(), http_request_context);
        Self {
            plugin_commands: None,
            plugin_consents: Arc::new(
                crate::infrastructure::persistence::MemoryPluginConsentStore::new(),
            ),
            plugin_bundle_storage: Arc::new(
                crate::infrastructure::persistence::MemoryPluginBundleStorage::new(),
            ),
            bundle_people: None,
            bundle_media: None,
            messages: None,
            bus: None,
            plugin_state_refetch: None,
            viewer_state: None,
            catalog_flight: Arc::new(crate::runtime::extension::host::CatalogFlight::default()),
            plugin_host: Arc::default(),
            app_identity: crate::runtime::extension::host::AppIdentity::default(),
            entry_availability: Arc::default(),
            server_clock: crate::runtime::link::server_clock::ServerClock::new(),
            http: None,
            session_guard: SessionGuard::new(current_user_id.clone(), "capability"),
            #[cfg(not(target_arch = "wasm32"))]
            endpoint: grpc_endpoint.into(),
            #[cfg(not(target_arch = "wasm32"))]
            channel: Arc::new(Mutex::new(None)),
            #[cfg(not(target_arch = "wasm32"))]
            current_user_id,
            default_tenant_id: crate::domain::config::model::defaults::normalize_tenant_id(
                default_tenant_id.into(),
            ),
            #[cfg(not(target_arch = "wasm32"))]
            http_request_context,
        }
    }
    /// Shares the client's server clock estimate, so catalogs the server
    /// issued expire on the server's clock, not the device's. Call it before
    /// [`Self::with_viewer_state`], whose driver keeps a clone of this API.
    pub(crate) fn with_server_clock(
        mut self,
        clock: crate::runtime::link::server_clock::ServerClock,
    ) -> Self {
        self.server_clock = clock;
        self
    }
    /// Reads plugin UI with the host's profile kept in `slot`
    /// ([`host_profile`]) and reports `identity` in the descriptor. Call it
    /// before [`Self::with_viewer_state`], whose driver keeps a clone of this API.
    pub(crate) fn with_plugin_host(
        mut self,
        slot: Arc<crate::runtime::extension::host::PluginHostSlot>,
        identity: crate::runtime::extension::host::AppIdentity,
    ) -> Self {
        self.plugin_host = slot;
        self.app_identity = identity;
        self
    }
    /// What plugin UI is read with now: the vocabulary, the native allowlist
    /// and the descriptor of the host's current profile.
    pub(crate) fn plugin_client(&self) -> crate::runtime::extension::host::PluginClient {
        crate::runtime::extension::host::PluginClient::of(
            self.plugin_host.profile().as_ref(),
            &self.app_identity,
            self.plugin_host.bundles.can_open(),
        )
    }
    /// The host's plugin UI profile (`plugin.set_host_profile` input), for an
    /// embedder that drives this API without an [`crate::runtime::session::ClientRuntime`]
    /// (acceptance harnesses). Without it views are read with vocabulary 1.
    pub(crate) fn with_plugin_host_profile(self, request: Value) -> Result<Self> {
        let profile = crate::runtime::extension::host::parse_profile(request, &self.app_identity)?;
        self.plugin_host.set(profile);
        Ok(self)
    }
    /// The host's part of plugin capabilities (consent, document capture,
    /// payment confirmation, location) for an embedder that drives this API
    /// without an [`crate::runtime::session::ClientRuntime`] (acceptance harnesses); like
    /// `ClientRuntime::set_plugin_capability_host`.
    pub(crate) fn with_plugin_capability_host(
        self,
        host: Option<Arc<dyn PluginCapabilityHost>>,
    ) -> Self {
        self.plugin_host.capability_host.set(host);
        self
    }
    /// Keeps capability consents in `store` (the user database) instead of
    /// memory. `None` keeps the store as it is.
    pub(crate) fn with_plugin_consent_store(
        mut self,
        store: Option<Arc<dyn crate::extension::capability::port::PluginConsentStore>>,
    ) -> Self {
        if let Some(store) = store {
            self.plugin_consents = store;
        }
        self
    }
    /// Keeps web bundle storage in `store` (the user database) instead of
    /// memory. `None` keeps the store as it is.
    pub(crate) fn with_plugin_bundle_storage(
        mut self,
        store: Option<Arc<dyn crate::extension::capability::port::PluginBundleStorage>>,
    ) -> Self {
        if let Some(store) = store {
            self.plugin_bundle_storage = store;
        }
        self
    }
    /// Lets `people.resolve` answer from local profiles: the page's
    /// conversation members when it has a conversation, otherwise people
    /// sharing a conversation with the viewer.
    pub(crate) fn with_bundle_people(
        mut self,
        profiles: Arc<dyn crate::domain::UserReader>,
        participants: Option<Arc<dyn crate::domain::ConversationParticipantStore>>,
    ) -> Self {
        self.bundle_people = Some(crate::runtime::extension::bundle::BundlePeople {
            profiles,
            participants,
        });
        self
    }
    /// Lets `media.read` read a plugin's private files through `media`.
    pub(crate) fn with_bundle_media(
        mut self,
        media: Arc<crate::runtime::session::media::MediaApi>,
    ) -> Self {
        self.bundle_media = Some(media);
        self
    }
    pub(crate) fn with_plugin_command_store(
        mut self,
        store: Option<Arc<dyn crate::extension::capability::port::PluginCommandStore>>,
    ) -> Self {
        self.plugin_commands = store;
        self
    }
    /// Enables plugin card state: present overlays the state stored on `messageId`,
    /// invoke writes a successful action's `data.messageState` back and publishes
    /// `MessageEvent::PluginStateChanged`.
    pub(crate) fn with_message_state(
        mut self,
        messages: Arc<dyn crate::domain::MessageStore>,
        bus: crate::events::EventBus,
    ) -> Self {
        self.messages = Some(messages);
        self.bus = Some(bus);
        self
    }
    /// Heals a card cached before the client knew shared state: presenting a card
    /// whose message has no shared layer reads that message back once
    /// ([`crate::application::commands::PluginStateRefetch`]).
    pub(crate) fn with_plugin_state_refetch(
        mut self,
        refetch: Arc<crate::application::commands::PluginStateRefetch>,
    ) -> Self {
        self.plugin_state_refetch = Some(refetch);
        self
    }
    /// Remembers presented cards (announced again when the catalog changes)
    /// and schedules their viewer layers (a message-content contribution's
    /// `viewerState`) in the background. Needs [`Self::with_message_state`]
    /// and the transport first, so call it last: the driver dispatches
    /// through a clone of this API taken here, without a driver of its own.
    pub(crate) fn with_viewer_state(mut self, current_user: Arc<RwLock<String>>) -> Self {
        let (Some(messages), Some(bus)) = (self.messages.clone(), self.bus.clone()) else {
            return self;
        };
        let driver = viewer::ViewerStateDriver::new(self.clone(), messages, bus, current_user);
        self.viewer_state = Some(driver);
        self
    }
    pub(crate) fn with_http_transport(mut self, http: HttpClient) -> Self {
        self.http = Some(http.with_core_bearer());
        self
    }
    async fn dispatch_http(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        tenant_id: Option<&str>,
        user_id: Option<&str>,
        message_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        let request_id = uuid::Uuid::new_v4().to_string();
        let expected_request_id = request_id.clone();
        let http = self.http.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "sdk.capability.http_unavailable",
            )
        })?;
        let result: CapabilityDispatchResult = self
            .session_guard
            .run_with_user(|identity| async move {
                let user = identity.ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::NotConnected,
                        "sdk.capability.session_required",
                    )
                })?;
                if tenant_id.is_some_and(|tenant| tenant != self.default_tenant_id)
                    || user_id.is_some_and(|expected| expected != user)
                {
                    return Err(CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        "sdk.capability.identity_override_denied",
                    ));
                }
                let mut request = serde_json::json!({
                    "capabilityId": capability_id, "payload": payload,
                    "conversationId": conversation_id, "requestId": request_id,
                    "expectedTenantId": self.default_tenant_id, "expectedUserId": user,
                });
                if let Some(message_id) = message_id {
                    request["messageId"] = Value::from(message_id);
                }
                let body: HttpApiResponse<CapabilityDispatchResult> = http
                    .post("/api/v1/capabilities/dispatch", &request)
                    .await
                    .map_err(crate::extension::capability::plugin_errors::localize_plugin_error)?;
                unwrap_api_response(body, "capability dispatch")
            })
            .await?;
        if result.request_id != expected_request_id || result.capability_id != capability_id {
            return Err(CoreSdkError::system(
                "capability response identity mismatch",
            ));
        }
        Ok(result)
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn connect(&self) -> Result<Channel> {
        let mut g = self.channel.lock().await;
        if g.is_none() {
            let ch = Endpoint::from_shared(self.endpoint.clone())
                .map_err(|e| CoreSdkError::system(format!("capability endpoint: {e}")))?
                .connect()
                .await
                .map_err(|e| CoreSdkError::system(format!("capability connect: {e}")))?;
            *g = Some(ch);
        }
        g.as_ref()
            .cloned()
            .ok_or_else(|| CoreSdkError::system("capability channel unavailable"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn enrich_metadata<T>(&self, req: &mut tonic::Request<T>, epoch: u64) -> Result<()> {
        self.http_request_context.ensure_core_epoch(epoch).await?;
        let user_id = self.current_user_id.read().await.clone();
        if !user_id.trim().is_empty() {
            let v = MetadataValue::try_from(user_id.trim())
                .map_err(|e| CoreSdkError::system(format!("x-user-id metadata: {e}")))?;
            req.metadata_mut().insert("x-user-id", v);
        }
        let tenant = crate::domain::config::model::defaults::normalize_tenant_id(
            self.default_tenant_id.trim(),
        );
        if !tenant.is_empty() {
            let v = MetadataValue::try_from(tenant.as_str())
                .map_err(|e| CoreSdkError::system(format!("x-tenant-id metadata: {e}")))?;
            req.metadata_mut().insert("x-tenant-id", v);
        }
        let trace = uuid::Uuid::new_v4().to_string();
        if let Ok(v) = MetadataValue::try_from(trace.as_str()) {
            req.metadata_mut().insert("x-trace-id", v);
        }
        for (k, v) in self.http_request_context.build_core_headers().await {
            if k.eq_ignore_ascii_case("authorization")
                && let Ok(mv) = MetadataValue::try_from(v.as_str())
            {
                req.metadata_mut().insert("authorization", mv);
            }
        }
        self.http_request_context.ensure_core_epoch(epoch).await?;
        Ok(())
    }

    pub async fn dispatch(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        tenant_id: Option<&str>,
        user_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.dispatch_with(
            capability_id,
            payload,
            conversation_id,
            tenant_id,
            user_id,
            None,
        )
        .await
    }

    /// [`Self::dispatch`] with the plugin card message a call comes from
    /// (`message_id`, a server message id): HTTP `messageId`, gRPC
    /// `message_id`. Core accepts a card call only from the message bound to
    /// the card's entity.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) async fn dispatch_with(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        tenant_id: Option<&str>,
        user_id: Option<&str>,
        message_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        if self.http.is_some() {
            return self
                .dispatch_http(
                    capability_id,
                    payload,
                    conversation_id,
                    tenant_id,
                    user_id,
                    message_id,
                )
                .await;
        }
        let epoch = self.http_request_context.core_epoch().await;
        let api = self.clone();
        let capability_id = capability_id.to_string();
        let conversation_id = conversation_id.map(str::to_string);
        let tenant_id = tenant_id.map(str::to_string);
        let user_id = user_id.map(str::to_string);
        let message_id = message_id.map(str::to_string);
        self.session_guard
            .run_with_user(move |session_user_id| async move {
                let user = session_user_id
                    .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
                if tenant_id
                    .as_deref()
                    .is_some_and(|id| id != api.default_tenant_id)
                    || user_id.as_deref().is_some_and(|id| id != user)
                {
                    return Err(CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        "sdk.capability.identity_override_denied",
                    ));
                }
                let tenant = api.default_tenant_id.clone();
                let payload_json = if payload.is_null() {
                    String::new()
                } else {
                    serde_json::to_string(&payload).map_err(|e| {
                        CoreSdkError::system(format!("capability payload json: {e}"))
                    })?
                };
                let ch = api.connect().await?;
                let mut client = CapabilityServiceClient::new(ch);
                let mut req = tonic::Request::new(DispatchCapabilityRequest {
                    capability_id,
                    tenant_id: tenant,
                    user_id: user,
                    conversation_id: conversation_id.unwrap_or_default(),
                    payload_json,
                    request_id: uuid::Uuid::new_v4().to_string(),
                    message_id: message_id.unwrap_or_default(),
                });
                api.enrich_metadata(&mut req, epoch).await?;
                let resp = client
                    .dispatch(req)
                    .await
                    .map_err(|s| CoreSdkError::system(format!("Dispatch: {}", s.message())))?;
                api.http_request_context.ensure_core_epoch(epoch).await?;
                let r = resp
                    .into_inner()
                    .result
                    .ok_or_else(|| CoreSdkError::system("Dispatch: empty result"))?;
                let data = if r.result_json.trim().is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(r.result_json.as_bytes()).unwrap_or(Value::Null)
                };
                let err = if r.error_message.is_empty() {
                    None
                } else {
                    Some(r.error_message)
                };
                Ok(CapabilityDispatchResult {
                    request_id: r.request_id,
                    success: r.success,
                    plugin_id: r.plugin_id,
                    capability_id: r.capability_id,
                    data,
                    error: err,
                })
            })
            .await
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) async fn dispatch_with(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        tenant_id: Option<&str>,
        user_id: Option<&str>,
        message_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.dispatch_http(
            capability_id,
            payload,
            conversation_id,
            tenant_id,
            user_id,
            message_id,
        )
        .await
    }
}

/// A presented card as the bindings return it: the view plus `stateVersion`
/// (local layer, 0 when none) and `sharedStateVersion` (shared layer, 0 when
/// none).
fn card_view_value(
    mut view: Value,
    state: &crate::extension::capability::ui::CardState,
) -> Result<Value> {
    if let Some(view) = view.as_object_mut() {
        view.insert(
            "stateVersion".into(),
            Value::from(state.local.as_ref().map_or(0, |state| state.version)),
        );
        view.insert(
            "sharedStateVersion".into(),
            Value::from(state.shared.as_ref().map_or(0, |state| state.version)),
        );
    }
    Ok(view)
}
fn card_view(
    view: flare_im_plugin_protocol::ui::ResolvedPluginView,
    state: &crate::extension::capability::ui::CardState,
) -> Result<Value> {
    card_view_value(
        serde_json::to_value(view).map_err(|_| CoreSdkError::system("plugin view encoding"))?,
        state,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityDescriptorDto {
    pub capability_id: String,
    pub plugin_id: String,
    pub version: String,
    pub scope: String,
    pub visibility: String,
    pub permissions: Vec<String>,
    pub message_types: Vec<String>,
    pub timeout_ms: u64,
    pub description: String,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/credential_family_tests.rs"]
mod credential_family_tests;
