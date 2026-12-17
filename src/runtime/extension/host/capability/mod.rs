//! Session-scoped capability calls and host integration.

use std::sync::Arc;

use serde_json::Value;
use tokio::sync::RwLock;

use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::CapabilityDispatchResult;
#[cfg(not(target_arch = "wasm32"))]
use crate::infrastructure::protocol::wire::capability::CapabilityCall;
pub use crate::infrastructure::protocol::wire::capability::CapabilityDescriptorDto;
#[cfg(not(target_arch = "wasm32"))]
use crate::infrastructure::transport::http::capability_grpc::CapabilityGrpc;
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
mod bundle_upload;
#[path = "capability_file_upload.rs"]
mod file_upload;
#[path = "capability_host_profile.rs"]
pub(crate) mod host_profile;
#[path = "capability_native.rs"]
pub(crate) mod native;
pub use crate::application::commands::extension::capability_host::{
    CapabilityConsentPrompt, CapabilityHostAnswer, CapturedFile, ConsentDecision,
    DocumentCapturePrompt, FilePickPrompt, LocationFix, LocationPrompt, PluginCapabilityHost,
};
pub use crate::runtime::extension::host::CapabilityHostRequests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_native_tests.rs"]
mod native_tests;
#[path = "capability_page.rs"]
mod page;
pub use file_upload::{PluginFileUploadPage, PluginFileUploadRequest};
#[path = "capability_app_notices.rs"]
mod app_notices;
mod flow;
#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_page_recovery_tests.rs"]
mod page_recovery_tests;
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
mod protected_file;
mod sensitive;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_ui_tests.rs"]
mod ui_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_ui_v2_tests.rs"]
mod ui_v2_tests;
pub(crate) use app_notices::AppNotices;
#[path = "capability_preview.rs"]
mod preview;
#[path = "capability_viewer.rs"]
mod viewer;

#[cfg(test)]
type DispatchDouble = Arc<
    dyn Fn(&str, Value) -> futures::future::BoxFuture<'static, Result<CapabilityDispatchResult>>
        + Send
        + Sync,
>;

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
    bundle_media: Option<Arc<crate::application::commands::media::operations::MediaOperations>>,
    /// Local message store and bus for plugin card state (`messageId` requests).
    messages: Option<Arc<dyn crate::domain::MessageStore>>,
    bus: Option<crate::events::EventBus>,
    /// Background read of a presented card's shared layer when its message has none.
    plugin_state_refetch: Option<Arc<crate::application::commands::PluginStateRefetch>>,
    /// Background reads of presented cards' viewer layers (`viewerState`).
    viewer_state: Option<Arc<viewer::ViewerStateDriver>>,
    /// Rewrites plugin cards' conversation previews per language and state.
    card_previews: Option<Arc<preview::CardPreviewDriver>>,
    catalog_flight: Arc<crate::runtime::extension::host::CatalogFlight>,
    catalog_body: Arc<tokio::sync::Mutex<Option<catalog::CatalogBody>>>,
    bundle_session_recovery: Arc<bundle_http::SessionRecovery>,
    catalog_projection: Arc<std::sync::Mutex<catalog_projection::CatalogProjection>>,
    catalog_records: Option<catalog_record::CatalogRecords>,
    flows: crate::runtime::extension::bundle::flows::FlowSessions,
    flow_records: Option<crate::runtime::extension::bundle::flows::FlowRecords>,
    /// The host's plugin UI profile, shared with the client across sessions:
    /// the vocabulary catalogs are read with, the descriptor sent with every
    /// catalog read and the native allowlist of every action.
    plugin_host: Arc<crate::runtime::extension::host::PluginHostSlot>,
    /// The application build and distribution the descriptor carries.
    app_identity: crate::runtime::extension::host::AppIdentity,
    /// The server clock estimate: a catalog's `validUntilMs` is the server's clock.
    server_clock: crate::runtime::link::server_clock::ServerClock,
    http: Option<HttpClient>,
    link_status: Option<Arc<arc_swap::ArcSwap<crate::events::ConnectionStatus>>>,
    pub(super) session_guard: SessionGuard,
    #[cfg(not(target_arch = "wasm32"))]
    grpc: Arc<CapabilityGrpc>,
    pub(super) default_app_id: String,
    #[cfg(test)]
    dispatch_double: Option<DispatchDouble>,
}

mod bundle_http;
mod catalog;
mod catalog_projection;
mod catalog_record;
mod presentation;

impl CapabilityApi {
    pub(crate) fn for_session(mut self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        self.session_guard.bind(watch);
        self
    }

    pub(crate) fn new(
        grpc_endpoint: impl Into<String>,
        current_user_id: Arc<RwLock<String>>,
        default_app_id: impl Into<String>,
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
            card_previews: None,
            catalog_flight: Arc::new(crate::runtime::extension::host::CatalogFlight::default()),
            catalog_body: Arc::default(),
            bundle_session_recovery: Arc::default(),
            plugin_host: Arc::default(),
            app_identity: crate::runtime::extension::host::AppIdentity::default(),
            catalog_projection: Arc::default(),
            catalog_records: None,
            flows: Default::default(),
            flow_records: None,
            server_clock: crate::runtime::link::server_clock::ServerClock::new(),
            http: None,
            link_status: None,
            #[cfg(test)]
            dispatch_double: None,
            session_guard: SessionGuard::new(current_user_id, "capability"),
            #[cfg(not(target_arch = "wasm32"))]
            grpc: Arc::new(CapabilityGrpc::new(
                grpc_endpoint.into(),
                http_request_context,
            )),
            default_app_id: crate::domain::config::model::defaults::normalize_app_id(
                default_app_id.into(),
            ),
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
    /// location) for an embedder that drives this API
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
            avatars: Default::default(),
        });
        self
    }
    /// Lets `media.read` read a plugin's private files through `media`.
    pub(crate) fn with_bundle_media(
        mut self,
        media: Arc<crate::application::commands::media::operations::MediaOperations>,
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
    /// Keeps plugin cards' conversation previews in each language of their
    /// document and current with their state layers, from the local catalog
    /// ([`preview::CardPreviewDriver`]). Needs [`Self::with_message_state`];
    /// call it before [`Self::with_viewer_state`], whose driver keeps a clone
    /// of this API.
    pub(crate) fn with_card_previews(
        mut self,
        conversations: Arc<dyn crate::domain::ConversationStore>,
        current_user: Arc<RwLock<String>>,
    ) -> Self {
        let (Some(messages), Some(bus)) = (self.messages.clone(), self.bus.clone()) else {
            return self;
        };
        let driver = preview::CardPreviewDriver::new(
            self.clone(),
            messages,
            conversations,
            bus,
            current_user,
        );
        self.card_previews = Some(driver);
        self
    }
    pub(crate) fn with_http_transport(mut self, http: HttpClient) -> Self {
        self.http = Some(http.with_core_bearer());
        self
    }

    pub(crate) fn with_link_status(
        mut self,
        status: Arc<arc_swap::ArcSwap<crate::events::ConnectionStatus>>,
    ) -> Self {
        self.link_status = Some(status);
        self
    }
    async fn dispatch_http(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        app_id: Option<&str>,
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
                if app_id.is_some_and(|app| app != self.default_app_id)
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
                    "expectedAppId": self.default_app_id, "expectedUserId": user,
                });
                if let Some(message_id) = message_id {
                    request["messageId"] = Value::from(message_id);
                }
                let body: HttpApiResponse<
                    crate::infrastructure::protocol::wire::capability::HttpCapabilityReply,
                > = http
                    .post("/api/v1/capabilities/dispatch", &request)
                    .await
                    .map_err(crate::extension::capability::plugin_errors::localize_plugin_error)?;
                unwrap_api_response(body, "capability dispatch").map(Into::into)
            })
            .await?;
        if result.request_id != expected_request_id || result.capability_id != capability_id {
            return Err(CoreSdkError::system(
                "capability response identity mismatch",
            ));
        }
        Ok(result)
    }

    pub async fn dispatch(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        app_id: Option<&str>,
        user_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        #[cfg(test)]
        if let Some(double) = &self.dispatch_double {
            return double(capability_id, payload).await;
        }
        self.dispatch_with(
            capability_id,
            payload,
            conversation_id,
            app_id,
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
        app_id: Option<&str>,
        user_id: Option<&str>,
        message_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        if self.http.is_some() {
            return self
                .dispatch_http(
                    capability_id,
                    payload,
                    conversation_id,
                    app_id,
                    user_id,
                    message_id,
                )
                .await;
        }
        let epoch = self.grpc.epoch().await;
        let api = self.clone();
        let capability_id = capability_id.to_string();
        let conversation_id = conversation_id.map(str::to_string);
        let app_id = app_id.map(str::to_string);
        let user_id = user_id.map(str::to_string);
        let message_id = message_id.map(str::to_string);
        self.session_guard
            .run_with_user(move |session_user_id| async move {
                let user = session_user_id
                    .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
                if app_id.as_deref().is_some_and(|id| id != api.default_app_id)
                    || user_id.as_deref().is_some_and(|id| id != user)
                {
                    return Err(CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        "sdk.capability.identity_override_denied",
                    ));
                }
                let reply = api
                    .grpc
                    .dispatch(
                        epoch,
                        CapabilityCall {
                            capability_id,
                            app_id: api.default_app_id.clone(),
                            user_id: user,
                            conversation_id: conversation_id.unwrap_or_default(),
                            message_id: message_id.unwrap_or_default(),
                            payload,
                            request_id: uuid::Uuid::new_v4().to_string(),
                        },
                    )
                    .await?;
                Ok(CapabilityDispatchResult {
                    request_id: reply.request_id,
                    success: reply.success,
                    plugin_id: reply.plugin_id,
                    capability_id: reply.capability_id,
                    data: reply.data,
                    error: reply.error,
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
        app_id: Option<&str>,
        user_id: Option<&str>,
        message_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.dispatch_http(
            capability_id,
            payload,
            conversation_id,
            app_id,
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
    view: flare_im_plugin_sdk_protocol::ui::ResolvedPluginView,
    state: &crate::extension::capability::ui::CardState,
) -> Result<Value> {
    card_view_value(
        serde_json::to_value(view).map_err(|_| CoreSdkError::system("plugin view encoding"))?,
        state,
    )
}

#[cfg(test)]
fn catalog_fixture_response(data: Value, digest: &Value) -> Value {
    use sha2::{Digest, Sha256};
    let mut content = data.clone();
    if let Some(fields) = content.as_object_mut() {
        fields.remove("version");
        fields.remove("validUntilMs");
    }
    let sha = format!("sha256:{:x}", Sha256::digest(content.to_string()));
    if digest == &Value::String(sha.clone()) {
        return serde_json::json!({"unchanged":true,"version":data["version"],"validUntilMs":data["validUntilMs"]});
    }
    serde_json::json!({"digest":sha,"catalog":data})
}

#[cfg(test)]
fn capability_http_fixture_reply(result: CapabilityDispatchResult, request: &Value) -> Vec<u8> {
    let data = if result.capability_id == flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION {
        let mut data = result.data;
        if let Some(plugins) = data["plugins"].as_array_mut() {
            for plugin in plugins {
                if !plugin["httpRoutes"].is_null() {
                    continue;
                }
                let routes: serde_json::Map<String, Value> = plugin["operations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .enumerate()
                    .map(|(index, operation)| {
                        let read = plugin["queryOperations"]
                            .as_array()
                            .is_some_and(|queries| queries.iter().any(|query| query == operation));
                        (
                            operation.to_owned(),
                            serde_json::json!({
                                "method": if read { "GET" } else { "POST" },
                                "path": format!("/fixture/{index}"), "audience": "user"
                            }),
                        )
                    })
                    .collect();
                if !routes.is_empty() {
                    plugin["httpRoutes"] = Value::Object(routes);
                }
            }
        }
        catalog_fixture_response(data, &request["payload"]["digest"])
    } else {
        result.data
    };
    serde_json::to_vec(&serde_json::json!({"code": 0, "data": {
        "request_id": result.request_id,
        "success": result.success,
        "plugin_id": result.plugin_id,
        "capability_id": result.capability_id,
        "data": data,
        "error": result.error,
    }}))
    .unwrap()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/credential_family_tests.rs"]
mod credential_family_tests;
