//! Web bundles (L3) for hosts: open a bundle page, carry its bridge messages,
//! and close it. The checks are the broker's
//! ([`crate::extension::capability::bundle::broker`]); hosts only move bytes
//! and draw what the engine hands them.
//!
//! Routes (`flare_capability_dispatch_json:<op>`; platform SDKs
//! `pluginBundleOpen`, ...):
//!
//! - `plugin_bundle_open` `{pluginId, contributionId, route?, arguments?,
//!   presentation?, conversation?: {id, type}, locale, theme, hostOrigin?}` →
//!   `{sessionId, origin, root, entry, csp, files?, hello}`. `root` is the
//!   cache directory of the verified files (native) or the `https` base of the
//!   unpacked copy on the sandbox domain (Web). `files` lists every file a
//!   native interceptor may serve (`path`, `contentType`, `size`); anything
//!   else is answered 403. `origin` is `https://{key}.plugin.flare.invalid`
//!   (Android), `flare-plugin://{key}` (iOS, Tauri) or `null` (Web, opaque),
//!   `key` being the app and plugin's origin key (D-03).
//! - `plugin_bundle_bridge` `{sessionId, envelope, userGesture?}` →
//!   `{envelope}` (post it back as it is) or `{host: {id, method, params}}`
//!   (draw it: `ui.navigate`, `ui.close`, `ui.setTitle`, `ui.toast`,
//!   `ui.confirm`, `ui.resize`, `ui.openExternal`, `clipboard.write`; then
//!   `plugin_bundle_host_result`). `userGesture` is the host's own record of a
//!   recent touch, never the bundle's claim.
//! - `plugin_bundle_host_result` `{sessionId, id, result? | error?}` →
//!   `{envelope}`; `error` is `cancelled`, `unavailable`, `gesture_required`,
//!   `timeout` or `not_found`.
//! - `plugin_bundle_host_event` `{event, payload, sessionId?}` for
//!   `theme.changed`, `locale.changed`, `visibility.changed` →
//!   `{deliveries: [{sessionId, envelope}]}` for the pages that subscribed.
//! - `plugin_bundle_close` `{sessionId}` → `{closed}`.
//! - `plugin_bundle_prefetch` `{wifi, idle}` → `{fetched}`: entry bundles
//!   fetched ahead (native, on Wi-Fi when idle).
//!
//! Events: `plugin.bundle_event` `{sessionId, envelope?, close?}` carries
//! what the engine sends on its own: `catalog.changed`, `entity.state`,
//! `lifecycle.revoked` (with `close`), and `close: "evicted"` when a newer
//! page took the place of the oldest.

use flare_im_plugin_sdk_protocol::bridge::{
    BridgeError, BridgeErrorCode, PluginHttpError, ReauthenticateParams, SealedRunParams,
    SealedRunResult,
};
use flare_im_plugin_sdk_protocol::manifest::SealedField;
use flare_im_plugin_sdk_protocol::ui::UiCatalog;
use serde_json::Value;

use crate::error::Result;
use crate::extension::capability::bundle::{self, broker::SessionContext};
use crate::runtime::extension::bundle as bundle_bridge;
use crate::runtime::extension::bundle::{
    BundleBridge, BundleHost, MAX_BUNDLE_MEDIA_BYTES, MediaBytes, bundle_error, http::HttpCall,
};
use crate::runtime::extension::host::PluginClient;
use crate::runtime::extension::host::capability::{CapabilityApi, PluginCallFuture};

use crate::extension::capability::bundle::choices;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleFallback {
    plugin_id: String,
    contribution_id: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IdlePrefetch {
    unmetered: bool,
    #[serde(default)]
    low_power: bool,
}

impl CapabilityApi {
    fn bundles(&self) -> BundleBridge {
        BundleBridge {
            plugin_host: Arc::clone(&self.plugin_host),
            storage: Arc::clone(&self.plugin_bundle_storage),
            people: self.bundle_people.clone(),
            messages: self.messages.clone(),
            bus: self.bus.clone(),
            session_guard: self.session_guard.clone(),
            app_id: self.default_app_id.clone(),
            http: self.http.clone(),
            flows: self.flows.clone(),
            flow_records: self.flow_records.clone(),
        }
    }

    /// Whether `plugin_bundle_open` would find a web bundle for
    /// `contribution_id` in `catalog`: the host reported a bundle runtime, the
    /// selected contribution opens a bundle the catalog serves, and the
    /// bundle's bridge is one this runtime speaks. Nothing is fetched and no
    /// session starts; the open itself can still fail (`unavailable`,
    /// `rejected`), and the host then falls back to the declarative page.
    pub(crate) fn bundle_offered(
        &self,
        catalog: &UiCatalog,
        plugin_id: &str,
        contribution_id: &str,
    ) -> bool {
        bundle_bridge::offered(&self.plugin_client(), catalog, plugin_id, contribution_id)
    }

    #[inline(never)]
    pub fn plugin_bundle_open(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.bundles().open(self, request).await })
    }

    #[inline(never)]
    pub fn plugin_bundle_bridge(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.bundles().bridge(self, request).await })
    }

    #[inline(never)]
    pub fn plugin_bundle_host_result(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.bundles().host_result(request) })
    }

    #[inline(never)]
    pub fn plugin_bundle_host_event(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.bundles().host_event(request) })
    }

    #[inline(never)]
    pub fn plugin_bundle_close(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.bundles().close(request) })
    }

    #[inline(never)]
    pub fn plugin_bundle_prefetch(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.bundles().prefetch(self, request).await })
    }

    pub(crate) fn reconcile_bundle_sessions(&self, catalog: &UiCatalog) {
        self.bundles().reconcile(catalog);
    }

    /// The session ended: its bundle pages, what it learned about bundles
    /// and its pages' uploads go with it.
    pub(crate) async fn end_bundle_sessions(&self, user: Option<&str>) {
        self.bundles().end(user).await;
        self.plugin_host.bundles.choices.forget();
        self.plugin_host.file_sessions.end();
        if let Some(user) = user {
            self.plugin_host
                .uploads
                .remove_user(&self.default_app_id, user);
        }
    }

    /// `{presentation, pluginId, contributionId, route?, arguments?,
    /// conversationId?, conversationType?, locale, messageId?, payload?}` →
    /// `{request}` to open as a bundle (add `theme`, then
    /// `plugin_bundle_open`), or `{}`: draw the declarative variant. Decided
    /// from the account's local catalog, without a network read: the path
    /// chosen reads the catalog fresh, and the bundle open falls back to the
    /// declarative page when the fresh catalog serves no bundle.
    pub fn plugin_bundle_open_request(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move {
            let place: choices::BundlePlace =
                crate::domain::content::policy::json::from_value(request)
                    .map_err(|_| crate::extension::capability::ui::invalid())?;
            let user = self.session_guard.capture_user().await?.unwrap_or_default();
            let offered = CapabilityApi::plugin_client(self)
                .descriptor
                .bundle
                .is_some()
                && !place.plugin_id.trim().is_empty()
                && !place.contribution_id.trim().is_empty()
                && !self
                    .plugin_host
                    .bundles
                    .choices
                    .is_declarative(&place.plugin_id, &place.contribution_id)
                // No local catalog yet: try the bundle; its open reads one.
                && self.local_catalog(&user).is_none_or(|local| {
                    self.bundle_offered(&local.catalog, &place.plugin_id, &place.contribution_id)
                });
            Ok(if offered {
                json!({ "request": choices::open_request(&place) })
            } else {
                json!({})
            })
        })
    }

    /// `{pluginId, contributionId, reason}` → `{declarative}`: the kit host
    /// fell back; a plain refusal (`not_offered`, `unsupported`) opens
    /// declaratively from now on, until the catalog may have changed.
    pub fn plugin_bundle_fell_back(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move {
            let fallback: BundleFallback =
                crate::domain::content::policy::json::from_value(request)
                    .map_err(|_| crate::extension::capability::ui::invalid())?;
            let declarative = self.plugin_host.bundles.choices.fell_back(
                &fallback.plugin_id,
                &fallback.contribution_id,
                &fallback.reason,
            );
            Ok(json!({ "declarative": declarative }))
        })
    }

    /// `{unmetered}` → `{fetched, superseded?}`: after the app stayed idle
    /// for [`choices::BUNDLE_PREFETCH_IDLE`] on an unmetered network, fetch
    /// the entry bundles ahead. Call it on sign-in, on a catalog invalidation
    /// and whenever the network changes; a later call supersedes one still
    /// idling, and `unmetered: false` only cancels.
    #[inline(never)]
    pub fn plugin_bundle_prefetch_when_idle(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move {
            let idle: IdlePrefetch = crate::domain::content::policy::json::from_value(request)
                .map_err(|_| crate::extension::capability::ui::invalid())?;
            let choices = &self.plugin_host.bundles.choices;
            choices.set_unmetered(idle.unmetered);
            choices.set_low_power(idle.low_power);
            let round = choices.next_prefetch_round();
            if !idle.unmetered || idle.low_power {
                return Ok(json!({ "fetched": 0 }));
            }
            crate::runtime::executor::delay(choices::BUNDLE_PREFETCH_IDLE).await;
            if !choices.is_prefetch_round(round) {
                return Ok(json!({ "fetched": 0, "superseded": true }));
            }
            self.bundles()
                .prefetch(self, json!({ "wifi": true, "idle": true }))
                .await
        })
    }

    pub(crate) fn spawn_incremental_bundle_prefetch(
        &self,
        candidates: Vec<(String, flare_im_plugin_sdk_protocol::bundle::WebBundleDecl)>,
        initial_delay: Option<std::time::Duration>,
    ) {
        if !self
            .plugin_host
            .bundles
            .choices
            .allows_background_prefetch()
        {
            return;
        }
        self.bundles()
            .spawn_incremental_prefetch(candidates, initial_delay);
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl BundleHost for CapabilityApi {
    fn plugin_client(&self) -> PluginClient {
        CapabilityApi::plugin_client(self)
    }

    async fn catalog(&self) -> Result<UiCatalog> {
        self.presentation_catalog().await
    }

    async fn fresh_catalog(&self) -> Result<UiCatalog> {
        Ok(self.fetch_plugin_ui_catalog().await?.1)
    }

    fn local_catalog_for_swr(&self, user: &str) -> Option<UiCatalog> {
        CapabilityApi::local_catalog_for_swr(self, user)
    }

    fn revalidate_catalog_in_background(&self, user: &str) {
        CapabilityApi::revalidate_catalog_in_background(self, user);
    }

    async fn http(
        &self,
        call: &HttpCall<'_>,
        operation: &str,
        input: Value,
    ) -> std::result::Result<Value, PluginHttpError> {
        self.dispatch_bundle_http(call, operation, input).await
    }

    async fn capability(&self, request: Value, session_id: &str) -> Result<Value> {
        self.bundle_capability_invoke(request, Some(session_id))
            .await
    }

    async fn upload_slot(
        &self,
        context: &SessionContext,
        session_id: &str,
        capability: flare_im_plugin_sdk_protocol::ui::NativeCapability,
        params: flare_im_plugin_sdk_protocol::bridge::BridgeDocumentCaptureParams,
    ) -> std::result::Result<Value, BridgeError> {
        self.run_bundle_upload(context, session_id, capability, params)
            .await
    }

    async fn slot_media_bytes(
        &self,
        context: &SessionContext,
        session_id: &str,
        file_id: &str,
        slot: &str,
    ) -> Result<(Vec<u8>, String)> {
        self.read_bundle_upload(context, session_id, file_id, slot)
            .await
    }

    async fn reauthenticate(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: ReauthenticateParams,
    ) -> std::result::Result<Value, BridgeError> {
        self.run_bundle_reauthentication(context, session_id, params)
            .await
    }

    async fn sealed_command(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: SealedRunParams,
        sealed: SealedField,
        locale: &str,
    ) -> std::result::Result<Value, BridgeError> {
        self.run_sealed_command(context, session_id, params, sealed, locale)
            .await
    }

    async fn view_protected(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: flare_im_plugin_sdk_protocol::bridge::UiViewProtectedParams,
    ) -> std::result::Result<Value, BridgeError> {
        self.open_protected_viewer(context, session_id, params)
            .await
    }

    async fn flow_start(
        &self,
        caller: bundle_bridge::flows::FlowCaller,
        params: flare_im_plugin_sdk_protocol::bridge::FlowStartParams,
        provider: String,
    ) -> std::result::Result<flare_im_plugin_sdk_protocol::bridge::FlowResult, BridgeError> {
        self.run_flow(super::flow::FlowCall {
            caller,
            provider,
            target: flare_im_plugin_sdk_protocol::manifest::FlowRef {
                plugin_id: params.plugin_id,
                flow: params.flow,
            },
            input: params.input.unwrap_or(Value::Null),
            platform: self.plugin_client().descriptor.platform,
            declared: false,
        })
        .await
    }

    async fn media_bytes(&self, file_id: &str) -> Option<Result<MediaBytes>> {
        let media = self.bundle_media.clone()?;
        Some(read_media_bytes(&media, file_id).await)
    }
}

/// How long the short-lived address `media.read` reads through lives, in seconds.
const MEDIA_READ_EXPIRES_SECS: i32 = 300;

/// A private file's bytes: the cached copy when there is one, else the copy
/// cached now (native), or the bytes behind the short-lived address (the
/// browser).
#[cfg(not(target_arch = "wasm32"))]
async fn read_media_bytes(
    media: &crate::application::commands::media::operations::MediaOperations,
    file_id: &str,
) -> Result<MediaBytes> {
    let access = media
        .access
        .resolve_media_access(file_id, MEDIA_READ_EXPIRES_SECS)
        .await?;
    let (path, stored_type) = match access.local_path.filter(|p| !p.is_empty()) {
        Some(path) => (path, None),
        None => {
            // Over the 32 MiB cache entry limit is far over the 4 MiB read limit.
            let cached = match media
                .cache_remote_media(file_id, MEDIA_READ_EXPIRES_SECS, None)
                .await
            {
                Err(e) if e.code() == Some(crate::error::ErrorCode::ResourceExhausted) => {
                    return Ok(MediaBytes::TooLarge);
                }
                other => other?,
            };
            let stored = Some(cached.mime_type).filter(|t| !t.is_empty());
            (cached.local_path, stored)
        }
    };
    let size = tokio::fs::metadata(&path)
        .await
        .map_err(|_| bundle_error("unavailable"))?
        .len();
    if size > MAX_BUNDLE_MEDIA_BYTES as u64 {
        return Ok(MediaBytes::TooLarge);
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| bundle_error("unavailable"))?;
    Ok(MediaBytes::Read(bytes, stored_type))
}

#[cfg(target_arch = "wasm32")]
async fn read_media_bytes(
    media: &crate::application::commands::media::operations::MediaOperations,
    file_id: &str,
) -> Result<MediaBytes> {
    use crate::infrastructure::transport::http::http_client_wasm::{FetchRequest, fetch_bytes};

    let access = media
        .access
        .resolve_media_access(file_id, MEDIA_READ_EXPIRES_SECS)
        .await?;
    let url = access
        .remote
        .map(|remote| remote.url)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| bundle_error("unavailable"))?;
    let bytes = fetch_bytes(
        crate::runtime::executor::spawn_background,
        FetchRequest {
            method: "GET",
            url,
            query: None,
            body: None,
            content_type: None,
            context_headers: Default::default(),
            extra_headers: None,
        },
    )
    .await?;
    if bytes.len() > MAX_BUNDLE_MEDIA_BYTES {
        return Ok(MediaBytes::TooLarge);
    }
    Ok(MediaBytes::Read(bytes, None))
}

/// A plugin operation's answer as the bridge result: `{data, commandId?}`,
/// or `operation_failed` with the plugin's own code; no other text.
pub(super) fn operation_result(
    response: Result<crate::runtime::extension::host::capability::CapabilityDispatchResult>,
    command_id: Option<String>,
) -> std::result::Result<Value, BridgeError> {
    let response = response.map_err(|e| bundle::broker::bridge_error_of(&e))?;
    if !response.success {
        let code = response.data.get("errorCode").and_then(Value::as_str);
        return Err(BridgeError::operation_failed(code.filter(|code| {
            !code.starts_with("PLUGIN_") && !code.starts_with("CAPABILITY_")
        })));
    }
    serde_json::to_value(SealedRunResult {
        data: response.data,
        command_id,
    })
    .map_err(|_| BridgeError::new(BridgeErrorCode::Internal))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/plugin_bundle_roster_tests.rs"]
mod roster_tests;
