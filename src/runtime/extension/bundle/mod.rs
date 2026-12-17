//! The web bundle bridge (L3): opens bundle pages, carries their bridge
//! messages and ends their sessions. The checks are the broker's
//! ([`crate::extension::capability::bundle::broker`]); what only the
//! capability facade can do (catalog reads, plugin operations, host
//! capabilities, media reads) it asks of a [`BundleHost`].

use std::collections::BTreeSet;
use std::sync::Arc;

use flare_im_plugin_sdk_protocol::bridge::{
    BRIDGE_VERSION, BridgeConversation, BridgeEnvelope, BridgeError, BridgeErrorCode, BridgeEvent,
    BridgeFailure, BridgeGrant, BridgeMethod, BridgePresentation, BridgeRequest, BridgeTheme,
    FlowResult, FlowStartParams, FlowStatus, HelloResult, PluginHttpError, ReauthenticateParams,
    RevokeReason, UiConfirmResult,
};
use flare_im_plugin_sdk_protocol::bundle::{BundleManifest, WebBundleDecl};
use flare_im_plugin_sdk_protocol::fields::Fields;
use flare_im_plugin_sdk_protocol::manifest::{SealedField, SealedKind};
use flare_im_plugin_sdk_protocol::ui::{NativeCapability, UiCatalog, valid_bundle_route};
use serde_json::{Map, Value, json};

use crate::error::{CoreSdkError, ErrorCode, Result};
#[cfg(not(target_arch = "wasm32"))]
use crate::extension::capability::bundle::provider::{BundleDeliveryError, BundleLease};
use crate::extension::capability::bundle::{
    self, broker::Admission, broker::BridgeSession, broker::SessionContext, events,
};
use crate::runtime::extension::host::{PluginClient, PluginHostSlot};
use crate::runtime::session::guard::SessionGuard;

mod people;

pub(crate) use crate::runtime::extension::bundle::people::BundlePeople;

/// What the bridge asks of the capability facade.
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
pub(crate) trait BundleHost: Send + Sync {
    /// The host's plugin UI profile as the client sends it.
    fn plugin_client(&self) -> PluginClient;
    /// The catalog plugin pages read (cached).
    async fn catalog(&self) -> Result<UiCatalog>;
    /// The catalog read again from the server.
    async fn fresh_catalog(&self) -> Result<UiCatalog>;
    /// Dispatch an authorized bundle HTTP call with its original command identity.
    async fn http(
        &self,
        call: &http::HttpCall<'_>,
        operation: &str,
        input: Value,
    ) -> std::result::Result<Value, PluginHttpError>;
    /// A host capability through the capability dispatch.
    async fn capability(&self, request: Value, session_id: &str) -> Result<Value>;
    async fn upload_slot(
        &self,
        context: &SessionContext,
        session_id: &str,
        capability: NativeCapability,
        params: flare_im_plugin_sdk_protocol::bridge::BridgeDocumentCaptureParams,
    ) -> std::result::Result<Value, BridgeError>;
    async fn slot_media_bytes(
        &self,
        context: &SessionContext,
        session_id: &str,
        file_id: &str,
        slot: &str,
    ) -> Result<(Vec<u8>, String)>;
    async fn reauthenticate(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: ReauthenticateParams,
    ) -> std::result::Result<Value, BridgeError>;
    async fn sealed_command(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: flare_im_plugin_sdk_protocol::bridge::SealedRunParams,
        sealed: SealedField,
        locale: &str,
    ) -> std::result::Result<Value, BridgeError>;
    async fn view_protected(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: flare_im_plugin_sdk_protocol::bridge::UiViewProtectedParams,
    ) -> std::result::Result<Value, BridgeError>;
    async fn flow_start(
        &self,
        caller: flows::FlowCaller,
        params: FlowStartParams,
        provider: String,
    ) -> std::result::Result<FlowResult, BridgeError>;
    /// A private file's bytes; `None` when this client reads no media.
    async fn media_bytes(&self, file_id: &str) -> Option<Result<MediaBytes>>;
}

/// What the bridge keeps of the client: the bundle sessions (in the plugin
/// host slot), bundle storage, who `people.resolve` may name, and the local
/// messages and bus card state is forwarded from.
#[derive(Clone)]
pub(crate) struct BundleBridge {
    pub plugin_host: Arc<PluginHostSlot>,
    pub storage: Arc<dyn crate::extension::capability::port::PluginBundleStorage>,
    pub people: Option<BundlePeople>,
    pub messages: Option<Arc<dyn crate::domain::MessageStore>>,
    pub bus: Option<crate::events::EventBus>,
    pub session_guard: SessionGuard,
    pub app_id: String,
    pub http: Option<crate::infrastructure::transport::http::HttpClient>,
    pub flows: flows::FlowSessions,
    pub flow_records: Option<flows::FlowRecords>,
}

pub(crate) fn bundle_error(reason: &str) -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::OperationNotSupported,
        format!("sdk.plugin_bundle.{reason}"),
    )
}

fn invalid() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        "sdk.plugin_bundle.invalid_request",
    )
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 192
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

// Host requests are read with the bridge's one field reader
// ([`flare_im_plugin_sdk_protocol::fields`]): only the named fields, each as its
// serde derive would read it.
struct OpenRequest {
    plugin_id: String,
    contribution_id: String,
    route: Option<String>,
    arguments: Map<String, Value>,
    presentation: BridgePresentation,
    conversation: Option<BridgeConversation>,
    locale: String,
    theme: BridgeTheme,
    /// Web: the app's origin, for the policy's `frame-ancestors`.
    host_origin: Option<String>,
    flow_id: Option<String>,
}

impl OpenRequest {
    fn read(value: Value) -> Option<Self> {
        let mut f = Fields::new(
            value,
            &[
                "pluginId",
                "contributionId",
                "route",
                "arguments",
                "presentation",
                "conversation",
                "locale",
                "theme",
                "hostOrigin",
                "flowId",
            ],
        )?;
        Some(Self {
            plugin_id: f.string("pluginId")?,
            contribution_id: f.string("contributionId")?,
            route: f.opt_string("route")?,
            arguments: f.object_or_empty("arguments")?,
            presentation: f.name_or(
                "presentation",
                BridgePresentation::parse,
                BridgePresentation::Page,
            )?,
            conversation: match f.optional("conversation") {
                None => None,
                Some(value) => Some(BridgeConversation::read(value)?),
            },
            locale: f.string_or_empty("locale")?,
            theme: BridgeTheme::read(f.take("theme")?)?,
            host_origin: f.opt_string("hostOrigin")?,
            flow_id: f.opt_string("flowId")?,
        })
    }
}

struct BridgeCall {
    session_id: String,
    envelope: String,
    user_gesture: bool,
}

impl BridgeCall {
    fn read(value: Value) -> Option<Self> {
        let mut f = Fields::new(value, &["sessionId", "envelope", "userGesture"])?;
        Some(Self {
            session_id: f.string("sessionId")?,
            envelope: f.string("envelope")?,
            user_gesture: f.bool_or_false("userGesture")?,
        })
    }
}

struct HostResult {
    session_id: String,
    id: String,
    result: Option<Value>,
    error: Option<BridgeErrorCode>,
}

impl HostResult {
    fn read(value: Value) -> Option<Self> {
        let mut f = Fields::new(value, &["sessionId", "id", "result", "error"])?;
        Some(Self {
            session_id: f.string("sessionId")?,
            id: f.string("id")?,
            result: f.optional("result"),
            error: f.opt_name("error", BridgeErrorCode::parse)?,
        })
    }
}

struct HostEvent {
    event: String,
    payload: Value,
    session_id: Option<String>,
}

impl HostEvent {
    fn read(value: Value) -> Option<Self> {
        let mut f = Fields::new(value, &["event", "payload", "sessionId"])?;
        Some(Self {
            event: f.string("event")?,
            payload: f.value_or("payload", || Value::Null),
            session_id: f.opt_string("sessionId")?,
        })
    }
}

/// `{sessionId}`.
fn session_ref(value: Value) -> Option<String> {
    Fields::new(value, &["sessionId"])?.string("sessionId")
}

/// `{wifi, idle}`, both `false` when absent.
fn prefetch_request(value: Value) -> Option<(bool, bool)> {
    let mut f = Fields::new(value, &["wifi", "idle"])?;
    Some((f.bool_or_false("wifi")?, f.bool_or_false("idle")?))
}

/// The answer of `plugin_bundle_bridge` and `plugin_bundle_host_result`.
fn answered(envelope: &BridgeEnvelope) -> Value {
    json!({ "envelope": serde_json::to_string(envelope).unwrap_or_default() })
}

/// Where the page's verified files are and what each one is.
struct Located {
    manifest: BundleManifest,
    root: String,
    files: Option<Value>,
    /// The policy's source (`script-src` and the rest).
    source: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    lease: BundleLease,
}

/// The plugin, the bundle reference of its selected contribution
/// `contribution_id` and the served bundle that reference names, when the
/// catalog offers one (`not_offered` otherwise).
pub(crate) fn offered_entry<'a>(
    catalog: &'a UiCatalog,
    plugin_id: &str,
    contribution_id: &str,
) -> Option<(
    &'a flare_im_plugin_sdk_protocol::ui::ClientPlugin,
    &'a flare_im_plugin_sdk_protocol::ui::UiBundleRef,
    &'a WebBundleDecl,
)> {
    let plugin = catalog.plugins.iter().find(|p| p.plugin_id == plugin_id)?;
    let reference = plugin
        .extensions
        .contributions
        .iter()
        .find(|c| c.id == contribution_id)?
        .bundle
        .as_ref()?;
    let entry = plugin
        .extensions
        .web_bundle(&reference.id)
        .filter(|entry| entry.validate_catalog().is_ok())?;
    Some((plugin, reference, entry))
}

/// Whether `plugin_bundle_open` would find a web bundle for
/// `contribution_id` in `catalog`: the host reported a bundle runtime, the
/// selected contribution opens a bundle the catalog serves, and the
/// bundle's bridge is one this runtime speaks. Nothing is fetched and no
/// session starts.
pub(crate) fn offered(
    client: &PluginClient,
    catalog: &UiCatalog,
    plugin_id: &str,
    contribution_id: &str,
) -> bool {
    let Some(runtime) = client.descriptor.bundle.clone() else {
        return false;
    };
    offered_entry(catalog, plugin_id, contribution_id)
        .is_some_and(|(_, _, entry)| entry.bridge <= runtime.bridge.min(BRIDGE_VERSION))
}

mod call;
pub(crate) mod flows;
pub(crate) mod http;
mod subscription;

fn page_capability(capability: NativeCapability) -> bool {
    matches!(
        capability,
        NativeCapability::Camera
            | NativeCapability::SelectImage
            | NativeCapability::SelectFile
            | NativeCapability::DocumentCapture
    )
}

fn bundle_capabilities(grant: &mut BridgeGrant, presentation: BridgePresentation) {
    grant.capabilities.retain(|&capability| {
        (page_capability(capability) && presentation == BridgePresentation::Page)
            || matches!(
                capability,
                NativeCapability::LocationOnce
                    | NativeCapability::ScanCode
                    | NativeCapability::Reauthenticate
            )
    });
}

fn discovery(
    grant: &BridgeGrant,
    profile: Option<&crate::runtime::extension::host::PluginHostProfile>,
) -> (BTreeSet<BridgeMethod>, BTreeSet<SealedKind>) {
    let sealed_kinds = profile.map(|p| p.sealed_kinds.clone()).unwrap_or_default();
    let host_methods = BridgeMethod::ALL
        .iter()
        .copied()
        .filter(|method| match method {
            BridgeMethod::FlowStart | BridgeMethod::FlowComplete => {
                profile.is_some_and(|p| p.flow_modal_stack)
            }
            BridgeMethod::UiViewProtected => profile.is_some_and(|p| p.protected_viewer),
            _ => true,
        })
        .collect();
    (
        grant.available_methods(&host_methods, &sealed_kinds),
        sealed_kinds,
    )
}

fn document_policy(
    located: &Located,
    entry: &WebBundleDecl,
    origin: &str,
    host_origin: Option<&str>,
) -> String {
    let frame_ancestors = host_origin
        .and_then(bundle::https_origin_of)
        .unwrap_or_else(|| "'none'".to_owned());
    // An opaque web page loads its files from the sandbox domain.
    let source = located
        .source
        .clone()
        .or_else(|| {
            (origin == "null")
                .then(|| entry.files.as_deref().and_then(bundle::https_origin_of))
                .flatten()
        })
        .unwrap_or_else(|| origin.to_owned());
    bundle::content_security_policy(&source, &frame_ancestors)
}

impl BundleBridge {
    pub(crate) async fn open(&self, host: &dyn BundleHost, request: Value) -> Result<Value> {
        if !self.plugin_host.bundles.can_open() {
            return Err(bundle_error("unsupported"));
        }
        let mut request = OpenRequest::read(request).ok_or_else(invalid)?;
        Self::validate_open_request(&request)?;
        let viewer = self.session_guard.capture_user().await?.ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::NotConnected, "sdk.capability.session_required")
        })?;
        let client = host.plugin_client();
        let runtime = client
            .descriptor
            .bundle
            .clone()
            .ok_or_else(|| bundle_error("unsupported"))?;
        let catalog = host.fresh_catalog().await?;
        let (plugin, reference, entry) =
            offered_entry(&catalog, &request.plugin_id, &request.contribution_id)
                .ok_or_else(|| bundle_error("not_offered"))?;
        if entry.bridge > runtime.bridge.min(BRIDGE_VERSION) {
            return Err(bundle_error("unsupported"));
        }
        let route = request.route.clone().unwrap_or(reference.route.clone());
        let located = self.locate_bundle(entry).await?;
        if located.manifest.id != entry.id
            || located.manifest.bridge != entry.bridge
            || located.manifest.uploads != entry.uploads
        {
            return Err(bundle_error("rejected"));
        }
        let host_native: BTreeSet<String> = client
            .native
            .iter()
            .map(|capability| capability.name().to_owned())
            .collect();
        let flow_open = self.prepare_flow_open(&mut request, &viewer)?;
        let mut grant = BridgeGrant::new(&located.manifest, entry, plugin, &host_native);
        grant.flow_entry = flow_open.is_some();
        let mut available = grant.clone();
        bundle_capabilities(&mut available, request.presentation);
        let (methods, sealed_kinds) = discovery(&available, self.plugin_host.profile().as_ref());
        // Capture card provenance from the host at open, never from a frame's bridge calls.
        let message_id = (request.presentation == BridgePresentation::Detail)
            .then(|| request.arguments.get("messageId").and_then(Value::as_str))
            .flatten()
            .filter(|id| valid_id(id))
            .map(str::to_owned);
        let context = SessionContext {
            app_id: self.app_id.clone(),
            viewer,
            plugin_id: plugin.plugin_id.clone(),
            plugin_version: plugin.version.clone(),
            contribution_id: request.contribution_id.clone(),
            route: route.clone(),
            bundle_id: entry.id.clone(),
            sha256: entry.sha256.clone(),
            conversation_id: request.conversation.as_ref().map(|c| c.id.clone()),
            message_id,
        };
        let sessions = &self.plugin_host.bundles.sessions;
        let hello = HelloResult {
            bridge: runtime.bridge.min(BRIDGE_VERSION),
            plugin_id: plugin.plugin_id.clone(),
            version: plugin.version.clone(),
            contribution_id: request.contribution_id.clone(),
            route,
            arguments: request.arguments,
            locale: request.locale,
            theme: request.theme,
            presentation: request.presentation,
            conversation: request.conversation,
            permissions: grant.permissions.clone(),
            capabilities: available.capabilities,
            methods,
            sealed_kinds,
            saved_state: sessions.take_saved_state(&context),
        };
        let key = bundle::plugin_key(&context.app_id, &context.plugin_id);
        let origin = bundle::bundle_origin(client.descriptor.platform, &key);
        let csp = document_policy(&located, entry, &origin, request.host_origin.as_deref());
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut session = BridgeSession::new(session_id.clone(), context, grant, hello.clone());
        session.errors = plugin.errors.clone().into();
        let entry_file = located.manifest.entry.clone();
        session.manifest = Some(located.manifest);
        if let Some((id, flow_page)) = flow_open {
            if !self.flows.bind_bundle(&id, &flow_page, &session_id) {
                return Err(invalid());
            }
            session.flow_id = Some(id);
        }
        #[cfg(not(target_arch = "wasm32"))]
        session.hold_files(located.lease);
        let evicted = sessions.insert(session);
        for session in evicted {
            self.ended(&session, None, "evicted");
        }
        self.watch_entity_state();
        let mut answer = json!({
            "sessionId": session_id,
            "origin": origin,
            "root": located.root,
            "entry": entry_file,
            "csp": csp,
            "hello": hello,
        });
        if let Some(files) = located.files {
            answer["files"] = files;
        }
        Ok(answer)
    }

    fn validate_open_request(request: &OpenRequest) -> Result<()> {
        if !valid_id(&request.plugin_id)
            || !valid_id(&request.contribution_id)
            || request.locale.len() > 64
            || request
                .route
                .as_deref()
                .is_some_and(|r| !valid_bundle_route(r))
            || request
                .flow_id
                .as_ref()
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_err())
            || request
                .conversation
                .as_ref()
                .is_some_and(|c| !valid_id(&c.id) || c.kind.len() > 32)
            || serde_json::to_vec(&request.arguments).map_or(true, |a| a.len() > 16 * 1024)
        {
            return Err(invalid());
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn locate_bundle(&self, entry: &WebBundleDecl) -> Result<Located> {
        let delivery = self
            .plugin_host
            .bundles
            .delivery()
            .ok_or_else(|| bundle_error("unsupported"))?;
        let delivered = delivery.open(entry).await.map_err(|error| match error {
            BundleDeliveryError::Unavailable => bundle_error("unavailable"),
            BundleDeliveryError::Rejected => bundle_error("rejected"),
        })?;
        let files: Vec<Value> = delivered.files.iter().map(|file| {
            json!({"path": file.path, "contentType": file.content_type, "size": file.size})
        }).collect();
        Ok(Located {
            manifest: delivered.manifest,
            root: delivered.root.to_string_lossy().into_owned(),
            files: Some(Value::Array(files)),
            source: None,
            lease: delivered.lease,
        })
    }

    #[cfg(target_arch = "wasm32")]
    async fn locate_bundle(&self, entry: &WebBundleDecl) -> Result<Located> {
        use crate::infrastructure::transport::http::http_client_wasm::{FetchRequest, fetch_bytes};
        use flare_im_plugin_sdk_protocol::bundle::BUNDLE_MANIFEST_ENTRY;
        let files = entry
            .files
            .as_ref()
            .ok_or_else(|| bundle_error("unavailable"))?;
        let source = bundle::https_origin_of(files).ok_or_else(|| bundle_error("rejected"))?;
        let bytes = fetch_bytes(
            crate::runtime::executor::spawn_background,
            FetchRequest {
                method: "GET",
                url: [files.as_str(), BUNDLE_MANIFEST_ENTRY].concat(),
                query: None,
                body: None,
                content_type: None,
                context_headers: Default::default(),
                extra_headers: None,
            },
        )
        .await
        .map_err(|_| bundle_error("unavailable"))?;
        let manifest = BundleManifest::from_json(&bytes).map_err(|_| bundle_error("rejected"))?;
        Ok(Located {
            manifest,
            source: Some(source),
            root: files.clone(),
            files: None,
        })
    }

    pub(crate) fn host_result(&self, request: Value) -> Result<Value> {
        let answer = HostResult::read(request).ok_or_else(invalid)?;
        let sessions = &self.plugin_host.bundles.sessions;
        let method = sessions
            .with(&answer.session_id, |s| s.host_call(&answer.id))
            .flatten()
            .ok_or_else(|| bundle_error("unknown_request"))?;
        let envelope = match (answer.error, answer.result) {
            (Some(code), None) => {
                let allowed = matches!(
                    code,
                    BridgeErrorCode::Cancelled
                        | BridgeErrorCode::Unavailable
                        | BridgeErrorCode::GestureRequired
                        | BridgeErrorCode::Timeout
                        | BridgeErrorCode::NotFound
                );
                BridgeEnvelope::failure(
                    Some(answer.id.clone()),
                    BridgeError::new(if allowed {
                        code
                    } else {
                        BridgeErrorCode::Unavailable
                    }),
                )
            }
            (None, result) => {
                let result = match method {
                    BridgeMethod::UiConfirm => result
                        .and_then(UiConfirmResult::read)
                        .map(|r| json!({ "confirmed": r.confirmed }))
                        .ok_or_else(invalid)?,
                    _ => json!({}),
                };
                BridgeEnvelope::success(answer.id.clone(), result)
            }
            (Some(_), Some(_)) => return Err(invalid()),
        };
        sessions.with(&answer.session_id, |s| s.finish(&answer.id));
        Ok(answered(&envelope))
    }

    #[inline(never)]
    pub(crate) fn host_event(&self, request: Value) -> Result<Value> {
        let event = HostEvent::read(request).ok_or_else(invalid)?;
        let (topic, payload) =
            events::host_event(&event.event, &event.payload).ok_or_else(invalid)?;
        let locale = (topic == BridgeEvent::LocaleChanged)
            .then(|| payload["locale"].as_str().map(str::to_owned))
            .flatten();
        let envelope =
            serde_json::to_string(&events::envelope(topic, payload)).map_err(|_| invalid())?;
        let deliveries: Vec<Value> = self
            .plugin_host
            .bundles
            .sessions
            .each(|session| {
                if event
                    .session_id
                    .as_deref()
                    .is_some_and(|id| id != session.id)
                {
                    return None;
                }
                if let Some(locale) = locale.as_deref() {
                    session.set_locale(locale);
                }
                session.subscribed(topic).then_some(())
            })
            .into_iter()
            .map(|(session_id, ())| json!({"sessionId": session_id, "envelope": envelope}))
            .collect();
        Ok(json!({ "deliveries": deliveries }))
    }

    #[inline(never)]
    pub(crate) fn close(&self, request: Value) -> Result<Value> {
        let session_id = session_ref(request).ok_or_else(invalid)?;
        let closed = self
            .plugin_host
            .bundles
            .sessions
            .remove(&session_id)
            .is_some();
        self.flows.close_bundle(&session_id, FlowStatus::Cancelled);
        if self.plugin_host.bundles.sessions.is_empty() {
            self.unwatch_entity_state();
        }
        Ok(json!({ "closed": closed }))
    }

    #[inline(never)]
    pub(crate) async fn prefetch(&self, host: &dyn BundleHost, request: Value) -> Result<Value> {
        let (wifi, idle) = prefetch_request(request).ok_or_else(invalid)?;
        if !wifi || !idle || host.plugin_client().descriptor.bundle.is_none() {
            return Ok(json!({ "fetched": 0 }));
        }
        self.prefetch_entry_bundles(host).await
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn prefetch_entry_bundles(&self, host: &dyn BundleHost) -> Result<Value> {
        let Some(delivery) = self.plugin_host.bundles.delivery() else {
            return Ok(json!({ "fetched": 0 }));
        };
        let catalog = host.catalog().await?;
        let mut fetched = 0;
        for (_, entry) in events::prefetch_candidates(&catalog) {
            if matches!(delivery.prefetch(&entry).await, Ok(true)) {
                fetched += 1;
            }
        }
        Ok(json!({ "fetched": fetched }))
    }

    #[cfg(target_arch = "wasm32")]
    async fn prefetch_entry_bundles(&self, _host: &dyn BundleHost) -> Result<Value> {
        Ok(json!({ "fetched": 0 }))
    }

    /// After a successful catalog read: close the pages it no longer serves,
    /// tell the others the catalog changed, and let the cache know which
    /// bundles are still named.
    pub(crate) fn reconcile(&self, catalog: &UiCatalog) {
        self.flows.reconcile(catalog);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(delivery) = self.plugin_host.bundles.delivery() {
            delivery.mark_referenced(&events::referenced_digests(catalog));
        }
        let sessions = &self.plugin_host.bundles.sessions;
        if sessions.is_empty() {
            return;
        }
        let revoked = sessions.each(|session| {
            let revoke = events::revocation(&session.context, catalog);
            if revoke.is_none()
                && let Some((plugin, _, entry)) = offered_entry(
                    catalog,
                    &session.context.plugin_id,
                    &session.context.contribution_id,
                )
                && let Some(manifest) = &session.manifest
            {
                if session.errors.as_ref() != plugin.errors.as_slice() {
                    session.errors = plugin.errors.clone().into();
                }
                let grant = BridgeGrant::new(manifest, entry, plugin, &BTreeSet::new());
                session.replace_http_grant(grant);
            }
            revoke.map(|reason| {
                let envelope = session.revoke(reason);
                (reason, envelope)
            })
        });
        for (session_id, (reason, envelope)) in revoked {
            if let Some(session) = sessions.remove(&session_id) {
                self.ended(&session, envelope.as_ref(), revoke_name(reason));
            }
        }
        let changed = serde_json::to_string(&events::catalog_changed()).unwrap_or_default();
        for (session_id, ()) in sessions.each(|session| {
            session
                .subscribed(BridgeEvent::CatalogChanged)
                .then_some(())
        }) {
            self.emit_bundle(&session_id, Some(changed.clone()), None);
        }
    }

    /// Ends every page (signing out) and removes what bundles stored for
    /// `user`.
    pub(crate) async fn end(&self, user: Option<&str>) {
        self.flows.end();
        for session in self.plugin_host.bundles.sessions.drain() {
            self.ended(&session, None, "signedOut");
        }
        self.unwatch_entity_state();
        if let Some(user) = user.filter(|u| !u.is_empty())
            && let Err(error) = self.storage.clear_user(&self.app_id, user).await
        {
            tracing::warn!(target: "flare_sdk.plugin", %error, "bundle storage not cleared");
        }
    }

    /// Tell the host a page ended (`close`), with the bundle's last event.
    fn ended(&self, session: &BridgeSession, envelope: Option<&BridgeEnvelope>, close: &str) {
        self.flows.close_bundle(
            &session.id,
            if envelope.is_some() {
                FlowStatus::Failed
            } else {
                FlowStatus::Cancelled
            },
        );
        let envelope = envelope.and_then(|e| serde_json::to_string(e).ok());
        self.emit_bundle(&session.id, envelope, Some(close.to_owned()));
    }

    fn emit_bundle(&self, session_id: &str, envelope: Option<String>, close: Option<String>) {
        if let Some(bus) = &self.bus {
            bus.publish(crate::events::SdkEvent::Plugin(
                crate::events::PluginEvent::Bundle {
                    session_id: session_id.to_owned(),
                    envelope,
                    close,
                },
            ));
        }
    }
}

/// The largest file `media.read` answers (the bundle file limit, D-05).
pub(crate) const MAX_BUNDLE_MEDIA_BYTES: usize =
    flare_im_plugin_sdk_protocol::bundle::MAX_WEB_BUNDLE_FILE_BYTES as usize;

/// What `media.read` read.
pub(crate) enum MediaBytes {
    /// The bytes and the type the local cache recorded, if any.
    Read(Vec<u8>, Option<String>),
    /// Over [`MAX_BUNDLE_MEDIA_BYTES`]; not read.
    TooLarge,
}

/// The type of an image by its first bytes: PNG, JPEG, GIF, WebP.
fn sniff_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// A recorded type usable in a `data:` address: `type/subtype` of
/// `[a-z0-9.+-]`, at most 64 bytes.
fn valid_content_type(value: &str) -> bool {
    let mut parts = value.split('/');
    let ok = |part: Option<&str>| {
        part.is_some_and(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".+-".contains(&b))
        })
    };
    value.len() <= 64 && ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// A request running ([`BundleBridge::run_bridge_request`]).
#[cfg(not(target_arch = "wasm32"))]
type Running<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Outcome> + Send + 'a>>;
#[cfg(target_arch = "wasm32")]
type Running<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Outcome> + 'a>>;

/// What running a request produced.
enum Outcome {
    Http(std::result::Result<Value, BridgeFailure>),
    /// The answer.
    Done(std::result::Result<Value, BridgeError>),
    /// The host draws it and answers with `plugin_bundle_host_result`.
    Host {
        method: BridgeMethod,
        params: Value,
    },
}

fn to_host(method: BridgeMethod, params: &impl serde::Serialize) -> Outcome {
    match serde_json::to_value(params) {
        Ok(params) => Outcome::Host { method, params },
        Err(_) => Outcome::Done(Err(BridgeError::new(BridgeErrorCode::Internal))),
    }
}

fn revoke_name(reason: RevokeReason) -> &'static str {
    match reason {
        RevokeReason::Withdrawn => "withdrawn",
        RevokeReason::Suspended => "suspended",
        RevokeReason::Disabled => "disabled",
        RevokeReason::Replaced => "replaced",
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/extension/bundle/media_tests.rs"]
mod media_tests;
