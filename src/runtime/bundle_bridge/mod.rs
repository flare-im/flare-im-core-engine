//! The web bundle bridge (L3): opens bundle pages, carries their bridge
//! messages and ends their sessions. The checks are the broker's
//! ([`crate::extension::capability::bundle::broker`]); what only the
//! capability facade can do (catalog reads, plugin operations, host
//! capabilities, media reads) it asks of a [`BundleHost`].

use std::collections::BTreeSet;
use std::sync::Arc;

use flare_im_plugin_protocol::bridge::{
    BRIDGE_VERSION, BridgeConversation, BridgeEnvelope, BridgeError, BridgeErrorCode, BridgeEvent,
    BridgeGrant, BridgeMethod, BridgePresentation, BridgeRequest, BridgeTheme, HelloResult,
    RevokeReason, UiConfirmResult,
};
use flare_im_plugin_protocol::bundle::{BundleManifest, WebBundleDecl};
use flare_im_plugin_protocol::fields::Fields;
use flare_im_plugin_protocol::ui::{NativeCapability, UiCatalog, valid_bundle_route};
use serde_json::{Map, Value, json};

use crate::error::{CoreSdkError, ErrorCode, Result};
#[cfg(not(target_arch = "wasm32"))]
use crate::extension::capability::bundle::provider::{BundleDeliveryError, BundleLease};
use crate::extension::capability::bundle::{
    self, broker::Admission, broker::BridgeSession, broker::SessionContext, events,
};
use crate::runtime::plugin_host::{PluginClient, PluginHostSlot};
use crate::runtime::session_guard::SessionGuard;

mod people;

pub(crate) use people::BundlePeople;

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
    /// `plugin.query`: the same dispatch as a declarative page's query.
    async fn query(
        &self,
        context: &SessionContext,
        operation: &str,
        input: Value,
    ) -> std::result::Result<Value, BridgeError>;
    /// `plugin.command`, journaled under its own `commandId` slot.
    async fn command(
        &self,
        context: &SessionContext,
        operation: &str,
        input: Value,
        command_id: Option<String>,
    ) -> std::result::Result<Value, BridgeError>;
    /// A host capability through the capability dispatch.
    async fn capability(&self, request: Value, session_id: &str) -> Result<Value>;
    /// A private file's bytes; `None` when this client reads no media.
    async fn media_bytes(&self, file_id: &str) -> Option<Result<MediaBytes>>;
}

/// What the bridge keeps of the client: the bundle sessions (in the plugin
/// host slot), bundle storage, who `people.resolve` may name, and the local
/// messages and bus card state is forwarded from.
#[derive(Clone)]
pub(crate) struct BundleBridge {
    pub plugin_host: Arc<PluginHostSlot>,
    pub storage: Arc<dyn crate::domain::PluginBundleStorage>,
    pub people: Option<BundlePeople>,
    pub messages: Option<Arc<dyn crate::domain::MessageStore>>,
    pub bus: Option<crate::events::EventBus>,
    pub session_guard: SessionGuard,
    pub tenant_id: String,
    pub http: Option<crate::infrastructure::transport::http::HttpClient>,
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
// ([`flare_im_plugin_protocol::fields`]): only the named fields, each as its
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
fn offered_entry<'a>(
    catalog: &'a UiCatalog,
    plugin_id: &str,
    contribution_id: &str,
) -> Option<(
    &'a flare_im_plugin_protocol::ui::ClientPlugin,
    &'a flare_im_plugin_protocol::ui::UiBundleRef,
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

/// The slot a bundle command is logged under: one per command, so the four
/// operations a page may run at once never share one, and a retry with the
/// same `commandId` finds its record.
pub(crate) fn command_slot(plugin_id: &str, bundle_id: &str, command_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest([bundle_id, ":", command_id].concat().as_bytes());
    [plugin_id, ".bundle.", &hex::encode(digest)[..24]].concat()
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

impl BundleBridge {

    pub(crate) async fn open(&self, host: &dyn BundleHost, request: Value) -> Result<Value> {
        if !self.plugin_host.bundles.can_open() {
            return Err(bundle_error("unsupported"));
        }
        let request = OpenRequest::read(request).ok_or_else(invalid)?;
        if !valid_id(&request.plugin_id)
            || !valid_id(&request.contribution_id)
            || request.locale.len() > 64
            || request
                .route
                .as_deref()
                .is_some_and(|r| !valid_bundle_route(r))
            || request
                .conversation
                .as_ref()
                .is_some_and(|c| !valid_id(&c.id) || c.kind.len() > 32)
            || serde_json::to_vec(&request.arguments).map_or(true, |a| a.len() > 16 * 1024)
        {
            return Err(invalid());
        }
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
        if located.manifest.id != entry.id || located.manifest.bridge != entry.bridge {
            return Err(bundle_error("rejected"));
        }
        let host_native: BTreeSet<String> = client
            .native
            .iter()
            .map(|capability| capability.name().to_owned())
            .collect();
        let grant = BridgeGrant::new(&located.manifest, entry, plugin, &host_native);
        // Capture card provenance from the host at open, never from a frame's bridge calls.
        let message_id = (request.presentation == BridgePresentation::Detail)
            .then(|| request.arguments.get("messageId").and_then(Value::as_str))
            .flatten()
            .filter(|id| valid_id(id))
            .map(str::to_owned);
        let context = SessionContext {
            tenant_id: self.tenant_id.clone(),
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
            capabilities: grant.capabilities.clone(),
            saved_state: sessions.take_saved_state(&context),
        };
        let key = bundle::plugin_key(&context.tenant_id, &context.plugin_id);
        let origin = bundle::bundle_origin(client.descriptor.platform, &key);
        let frame_ancestors = request
            .host_origin
            .as_deref()
            .and_then(bundle::https_origin_of)
            .unwrap_or_else(|| "'none'".to_owned());
        // An opaque web page loads its files from the sandbox domain, so the
        // policy names that domain; every other host serves its own origin.
        let source = located
            .source
            .clone()
            .or_else(|| {
                (origin == "null")
                    .then(|| entry.files.as_deref().and_then(bundle::https_origin_of))
                    .flatten()
            })
            .unwrap_or_else(|| origin.clone());
        let csp = bundle::content_security_policy(&source, &frame_ancestors);
        let session_id = uuid::Uuid::new_v4().to_string();
        let session = BridgeSession::new(session_id.clone(), context, grant, hello.clone());
        #[cfg(not(target_arch = "wasm32"))]
        let session = {
            let mut session = session;
            session.hold_files(located.lease);
            session
        };
        let evicted = sessions.insert(session);
        for session in evicted {
            self.ended(&session, None, "evicted");
        }
        self.watch_entity_state();
        let mut answer = json!({
            "sessionId": session_id,
            "origin": origin,
            "root": located.root,
            "entry": located.manifest.entry,
            "csp": csp,
            "hello": hello,
        });
        if let Some(files) = located.files {
            answer["files"] = files;
        }
        Ok(answer)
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
        use flare_im_plugin_protocol::bundle::BUNDLE_MANIFEST_ENTRY;
        let files = entry
            .files
            .as_ref()
            .ok_or_else(|| bundle_error("unavailable"))?;
        let source = bundle::https_origin_of(files).ok_or_else(|| bundle_error("rejected"))?;
        let bytes = crate::infrastructure::transport::http::http_client_wasm::fetch_bytes(
            "GET",
            [files.as_str(), BUNDLE_MANIFEST_ENTRY].concat(),
            None,
            None,
            None,
            Default::default(),
            None,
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

    pub(crate) async fn bridge(&self, host: &dyn BundleHost, request: Value) -> Result<Value> {
        let call = BridgeCall::read(request).ok_or_else(invalid)?;
        let host_bridge = host
            .plugin_client()
            .descriptor
            .bundle
            .map_or(BRIDGE_VERSION, |runtime| runtime.bridge.min(BRIDGE_VERSION));
        let now = chrono::Utc::now().timestamp_millis();
        let sessions = &self.plugin_host.bundles.sessions;
        let Some(admission) = sessions.with(&call.session_id, |session| {
            session.admit(call.envelope.as_bytes(), host_bridge, now)
        }) else {
            // The page outlived its session (closed, revoked, signed out).
            let id = serde_json::from_slice::<Value>(call.envelope.as_bytes())
                .ok()
                .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned));
            return Ok(answered(&bundle::broker::failure(
                id,
                BridgeErrorCode::Revoked,
            )));
        };
        let (id, request) = match admission {
            Admission::Answer(envelope) => return Ok(answered(&envelope)),
            Admission::Run { id, request } => (id, request),
        };
        let Some((context, hello)) =
            sessions.with(&call.session_id, |s| (s.context.clone(), s.hello().clone()))
        else {
            return Ok(answered(&bundle::broker::failure(
                Some(id),
                BridgeErrorCode::Revoked,
            )));
        };
        let outcome = self
            .run_bridge_request(host, 
                &context,
                &call.session_id,
                &hello,
                request,
                call.user_gesture,
            )
            .await;
        match outcome {
            Outcome::Host { method, params } => {
                let handed = sessions
                    .with(&call.session_id, |s| s.hand_to_host(&id, method))
                    .unwrap_or(false);
                if !handed {
                    sessions.with(&call.session_id, |s| s.finish(&id));
                    return Ok(answered(&bundle::broker::failure(
                        Some(id),
                        BridgeErrorCode::RateLimited,
                    )));
                }
                Ok(json!({"host": {"id": id, "method": method.name(), "params": params}}))
            }
            Outcome::Done(result) => {
                let live = sessions
                    .with(&call.session_id, |s| {
                        s.finish(&id);
                        s.revoked().is_none()
                    })
                    .unwrap_or(false);
                if !live {
                    return Ok(answered(&bundle::broker::failure(
                        Some(id),
                        BridgeErrorCode::Revoked,
                    )));
                }
                let envelope = match result {
                    Ok(value) => BridgeEnvelope::success(id, value),
                    Err(error) => BridgeEnvelope::failure(Some(id), error),
                };
                Ok(answered(&envelope))
            }
        }
    }

    /// Runs a request that passed the broker's checks. Each kind of request
    /// runs as its own future, so this is a plain dispatch rather than one
    /// state machine holding every call a bundle can make.
    fn run_bridge_request<'a>(
        &'a self,
        host: &'a dyn BundleHost,
        context: &'a SessionContext,
        session_id: &'a str,
        hello: &'a HelloResult,
        request: BridgeRequest,
        user_gesture: bool,
    ) -> Running<'a> {
        let now = |outcome: Outcome| -> Running<'a> { Box::pin(std::future::ready(outcome)) };
        let fixed = |code: BridgeErrorCode| now(Outcome::Done(Err(BridgeError::new(code))));
        match request {
            BridgeRequest::PluginQuery(params) => Box::pin(async move {
                Outcome::Done(
                    host.query(context, &params.operation, params.input)
                        .await,
                )
            }),
            BridgeRequest::PluginCommand(params) => Box::pin(async move {
                Outcome::Done(
                    host.command(
                        context,
                        &params.operation,
                        params.input,
                        params.command_id,
                    )
                    .await,
                )
            }),
            BridgeRequest::UiNavigate(params) => match params.page.clone() {
                Some(page) => Box::pin(async move {
                    if self.offers_page(host, context, &page).await {
                        to_host(BridgeMethod::UiNavigate, &params)
                    } else {
                        Outcome::Done(Err(BridgeError::new(BridgeErrorCode::NotFound)))
                    }
                }),
                None => now(to_host(BridgeMethod::UiNavigate, &params)),
            },
            BridgeRequest::UiClose(params) => now(to_host(BridgeMethod::UiClose, &params)),
            BridgeRequest::UiSetTitle(params) => now(to_host(BridgeMethod::UiSetTitle, &params)),
            BridgeRequest::UiToast(params) => now(to_host(BridgeMethod::UiToast, &params)),
            BridgeRequest::UiConfirm(params) => now(to_host(BridgeMethod::UiConfirm, &params)),
            BridgeRequest::UiResize(params) => now(to_host(BridgeMethod::UiResize, &params)),
            BridgeRequest::UiOpenExternal(params) => {
                now(to_host(BridgeMethod::UiOpenExternal, &params))
            }
            BridgeRequest::ClipboardWrite(params) => {
                // The host's own record of a touch; the bundle cannot claim one.
                if !user_gesture {
                    return fixed(BridgeErrorCode::GestureRequired);
                }
                now(to_host(BridgeMethod::ClipboardWrite, &params))
            }
            BridgeRequest::UiSaveState(params) => {
                self.plugin_host
                    .bundles
                    .sessions
                    .save_state(context, params.state);
                now(Outcome::Done(Ok(json!({}))))
            }
            BridgeRequest::HostCapability(params) => {
                if !user_gesture {
                    return fixed(BridgeErrorCode::GestureRequired);
                }
                Box::pin(async move {
                    Outcome::Done(
                        self.bundle_capability(host, 
                            context,
                            session_id,
                            hello,
                            params.name,
                            params.params,
                        )
                        .await,
                    )
                })
            }
            BridgeRequest::PeopleResolve(params) => Box::pin(async move {
                Outcome::Done(self.bundle_people(context, &params.user_ids).await)
            }),
            BridgeRequest::MediaRead(params) => Box::pin(async move {
                Outcome::Done(self.bundle_media_read(host, context, &params.file_id).await)
            }),
            request @ (BridgeRequest::StorageGet(_)
            | BridgeRequest::StorageSet(_)
            | BridgeRequest::StorageRemove(_)
            | BridgeRequest::StorageKeys(_)) => Box::pin(async move {
                let scope = crate::domain::PluginBundleStorageScope {
                    tenant_id: context.tenant_id.clone(),
                    user_id: context.viewer.clone(),
                    plugin_id: context.plugin_id.clone(),
                };
                Outcome::Done(
                    bundle::storage::run_storage(
                        self.storage.as_ref(),
                        &scope,
                        &request,
                    )
                    .await
                    .map_err(BridgeError::new),
                )
            }),
            // Answered by the broker itself.
            BridgeRequest::Hello(_)
            | BridgeRequest::EventsSubscribe(_)
            | BridgeRequest::DiagLog(_) => fixed(BridgeErrorCode::Internal),
        }
    }

    /// `host.capability`: a payment confirmation (the only way to a transient
    /// operation) of an order a `plugin.command` of this plugin returned,
    /// named by `{orderId}`, or a location fix (`{precision}`), through the
    /// capability dispatch with its allowlists and consent. A confirmed
    /// payment answers with the order operation's `data`, a fix with
    /// `{location}`.
    async fn bundle_capability(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        session_id: &str,
        hello: &HelloResult,
        name: NativeCapability,
        params: Option<Value>,
    ) -> std::result::Result<Value, BridgeError> {
        let platform = host.plugin_client().descriptor.platform;
        let mut request = json!({
            "pluginId": context.plugin_id,
            "capability": name,
            "platform": platform,
            "userGesture": true,
        });
        match name {
            NativeCapability::PaymentConfirmation => {
                let order_id = params
                    .as_ref()
                    .and_then(|p| p.get("orderId"))
                    .filter(|id| id.is_string())
                    .cloned()
                    .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
                request["orderId"] = order_id;
            }
            NativeCapability::LocationOnce => {
                if let Some(params) = params {
                    request["params"] = params;
                }
            }
            NativeCapability::Camera
            | NativeCapability::Microphone
            | NativeCapability::SelectImage
            | NativeCapability::SelectFile => {
                if hello.presentation != BridgePresentation::Page {
                    return Err(BridgeError::new(BridgeErrorCode::Unavailable));
                }
                let mut params = Fields::new(params.unwrap_or(Value::Null), &["into"])
                    .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
                let into = params
                    .string("into")
                    .filter(|id| valid_id(id))
                    .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
                request["page"] =
                    json!({"pluginId": context.plugin_id, "page": context.contribution_id});
                request["into"] = json!(into);
                request["locale"] = json!(hello.locale);
                request["arguments"] = json!(hello.arguments);
            }
            NativeCapability::ScanCode if params.is_none() => {}
            NativeCapability::ScanCode => {
                return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
            }
            _ => return Err(BridgeError::new(BridgeErrorCode::Unavailable)),
        }
        if let Some(conversation) = &context.conversation_id {
            request["conversationId"] = Value::String(conversation.clone());
        }
        let mut outcome = host
            .capability(request, session_id)
            .await
            .map_err(|e| bundle::broker::bridge_error_of(&e))?;
        match outcome.get("kind").and_then(Value::as_str) {
            Some("operation") => {
                let response = outcome["response"].take();
                if response["success"] != Value::Bool(true) {
                    let code = response["data"]["errorCode"].as_str();
                    return Err(BridgeError::operation_failed(code.filter(|code| {
                        !code.starts_with("PLUGIN_") && !code.starts_with("CAPABILITY_")
                    })));
                }
                Ok(json!({ "data": response["data"] }))
            }
            Some("location") => Ok(json!({ "location": outcome["location"] })),
            Some("input") => Ok(outcome["value"].take()),
            Some("scan") => Ok(json!({"text": outcome["text"], "format": outcome["format"]})),
            Some("denied" | "cancelled") => Err(BridgeError::new(BridgeErrorCode::Cancelled)),
            _ => Err(BridgeError::new(BridgeErrorCode::Unavailable)),
        }
    }

    /// `media.read`: a private file this plugin uploaded for this viewer
    /// through the engine ([`crate::runtime::plugin_host::PluginUploads`]; any other
    /// id, a chat file's included, answers `not_found`), read through the
    /// path hosts read image blocks' files with (`resolve_media_access`),
    /// answered as a `data:`
    /// address, the one form a bundle's policy loads on every platform
    /// (`img-src` allows `data:`; the page's own origin and the app's
    /// `blob:` addresses are not the same). The bytes are read by the engine:
    /// the cached copy on native targets, the short-lived address otherwise.
    /// Files over [`MAX_BUNDLE_MEDIA_BYTES`] answer `payload_too_large`.
    async fn bundle_media_read(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        file_id: &str,
    ) -> std::result::Result<Value, BridgeError> {
        use base64::Engine as _;
        if !self.plugin_host.uploads.owns(
            &context.tenant_id,
            &context.viewer,
            &context.plugin_id,
            file_id,
        ) {
            return Err(BridgeError::new(BridgeErrorCode::NotFound));
        }
        let MediaBytes::Read(bytes, stored_type) = host
            .media_bytes(file_id)
            .await
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?
            .map_err(|e| bundle::broker::bridge_error_of(&e))?
        else {
            return Err(BridgeError::new(BridgeErrorCode::PayloadTooLarge));
        };
        if bytes.is_empty() {
            return Err(BridgeError::new(BridgeErrorCode::NotFound));
        }
        let content_type = sniff_content_type(&bytes)
            .map(str::to_owned)
            .or(stored_type.filter(|t| valid_content_type(t)))
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        let url = format!(
            "data:{content_type};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        serde_json::to_value(flare_im_plugin_protocol::bridge::MediaReadResult {
            url,
            content_type: Some(content_type),
            size: Some(bytes.len() as u64),
        })
        .map_err(|_| BridgeError::new(BridgeErrorCode::Internal))
    }

    async fn offers_page(&self, host: &dyn BundleHost, context: &SessionContext, page: &str) -> bool {
        let Ok(catalog) = host.catalog().await else {
            return false;
        };
        catalog.plugins.iter().any(|plugin| {
            plugin.plugin_id == context.plugin_id
                && plugin.extensions.contributions.iter().any(|c| {
                    c.id == page
                        && c.kind == flare_im_plugin_protocol::manifest::UiContributionKind::Page
                })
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
        let envelope =
            serde_json::to_string(&events::envelope(topic, payload)).map_err(|_| invalid())?;
        let deliveries: Vec<Value> = self
            .plugin_host
            .bundles
            .sessions
            .each(|session| {
                (event
                    .session_id
                    .as_deref()
                    .is_none_or(|id| id == session.id)
                    && session.subscribed(topic))
                .then_some(())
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
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(delivery) = self.plugin_host.bundles.delivery() {
            delivery.mark_referenced(&events::referenced_digests(catalog));
        }
        let sessions = &self.plugin_host.bundles.sessions;
        if sessions.is_empty() {
            return;
        }
        let revoked = sessions.each(|session| {
            events::revocation(&session.context, catalog).map(|reason| {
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

    /// A catalog notice: with pages open, read the catalog now so a withdrawn
    /// bundle's pages close without waiting for the host to read it.
    pub(crate) async fn refresh(&self, host: &dyn BundleHost) {
        if self.plugin_host.bundles.sessions.is_empty() {
            return;
        }
        if let Err(error) = host.fresh_catalog().await {
            tracing::debug!(target: "flare_sdk.plugin", %error, "bundle catalog refresh failed");
        }
    }

    /// Ends every page (signing out) and removes what bundles stored for
    /// `user`.
    pub(crate) async fn end(&self, user: Option<&str>) {
        for session in self.plugin_host.bundles.sessions.drain() {
            self.ended(&session, None, "signedOut");
        }
        self.unwatch_entity_state();
        if let Some(user) = user.filter(|u| !u.is_empty())
            && let Err(error) = self
                .storage
                .clear_user(&self.tenant_id, user)
                .await
        {
            tracing::warn!(target: "flare_sdk.plugin", %error, "bundle storage not cleared");
        }
    }

    /// Tell the host a page ended (`close`), with the bundle's last event.
    fn ended(&self, session: &BridgeSession, envelope: Option<&BridgeEnvelope>, close: &str) {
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

    /// While a page is open, forward the shared state of the cards of its
    /// plugin in its conversation (`entity.state`).
    fn watch_entity_state(&self) {
        let Some(bus) = self.bus.clone() else {
            return;
        };
        let mut watch = self
            .plugin_host
            .bundles
            .entity_watch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if watch.is_some() {
            return;
        }
        let bridge = self.clone();
        *watch = Some(bus.on_event_type(
            crate::events::SdkEventType::Message(
                crate::events::MessageEventType::PluginStateChanged,
            ),
            move |event| {
                if let crate::events::SdkEvent::Message(
                    crate::events::MessageEvent::PluginStateChanged {
                        conversation_id,
                        message_id,
                        ..
                    },
                ) = event.as_ref()
                {
                    let bridge = bridge.clone();
                    let (conversation_id, message_id) =
                        (conversation_id.clone(), message_id.clone());
                    crate::infrastructure::util::background::spawn_background(async move {
                        bridge.forward_entity_state(&conversation_id, &message_id)
                            .await;
                    });
                }
            },
        ));
    }

    fn unwatch_entity_state(&self) {
        // Dropping the subscription ends it (and the API clone it held).
        let _ = self
            .plugin_host
            .bundles
            .entity_watch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }

    async fn forward_entity_state(&self, conversation_id: &str, message_id: &str) {
        let Some(messages) = &self.messages else {
            return;
        };
        let Ok(Some(message)) = messages.get(message_id).await else {
            return;
        };
        let Some(card) = message.plugin_message() else {
            return;
        };
        let Some(state) = message.plugin_shared_state(None) else {
            return;
        };
        let deliveries = self.plugin_host.bundles.sessions.each(|session| {
            if !session.subscribed(BridgeEvent::EntityState) {
                return None;
            }
            events::entity_state(&session.context, &card.plugin_id, conversation_id, &state)
        });
        for (session_id, envelope) in deliveries {
            self.emit_bundle(&session_id, serde_json::to_string(&envelope).ok(), None);
        }
    }
}

/// The largest file `media.read` answers (the bundle file limit, D-05).
pub(crate) const MAX_BUNDLE_MEDIA_BYTES: usize =
    flare_im_plugin_protocol::bundle::MAX_WEB_BUNDLE_FILE_BYTES as usize;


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
    /// The answer.
    Done(std::result::Result<Value, BridgeError>),
    /// The host draws it and answers with `plugin_bundle_host_result`.
    Host { method: BridgeMethod, params: Value },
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
mod media_tests;
