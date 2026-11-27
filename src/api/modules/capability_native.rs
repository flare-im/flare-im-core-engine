//! Generic dispatch of plugin host capabilities (`plugin_capability_invoke`):
//! the three allowlists, the host's part, and what the engine does with its
//! result. No plugin is known here; capabilities are named for what they do.
//!
//! A capability runs only when all three allow it:
//! 1. the plugin's signed manifest declares it (`clientExtensions.nativeCapabilities`,
//!    as the tenant-approved catalog carries it);
//! 2. the host profile allows it (`plugin.set_host_profile` `nativeAllowlist`);
//! 3. the viewer consents ([`super::consent`]; none asked for `clipboardWrite`,
//!    `selectImage` and `selectFile`).
//!
//! Then the host does its part through [`PluginCapabilityHost`] and the
//! engine handles the result:
//! - `documentCapture`, and `selectImage` / `camera` / `selectFile` with an
//!   `into`: the host's file is uploaded privately through the page input's
//!   declared upload ([`CapabilityApi::plugin_file_upload`]) and the
//!   reference comes back for the `into` input: `{kind: "input", input,
//!   value: {fileId}}`.
//! - `locationOnce`: the fix, truncated to the declared precision
//!   ([`UiLocationValue::truncate`]), comes back for the `location` input of
//!   the same precision its `into` names: `{kind: "input", input, value:
//!   {latitude, longitude, accuracyM, precision}}`.
//! - `paymentConfirmation`: the order is one the engine recorded from an
//!   operation result of the same plugin and viewer (`data.confirmation`,
//!   returned with that result as `confirmation`); the host or bundle names
//!   it by `orderId` and the host draws the recorded order. Its operation is
//!   one of the plugin's catalog `transientOperations`. The credential the
//!   host collects goes only to the catalog's payment provider, which
//!   answers with a one-time ticket; the order's operation is then called
//!   with `{orderId, ticket}`: `{kind: "operation", response}`.
//! - `clipboardWrite`, `microphone`, and a pick without `into`: nothing for
//!   the engine to do; `{kind: "host", capability}` tells the host to go on.
//!
//! Every outcome is a value except a broken request or a closed order:
//! `{kind: "denied"}` (no consent), `{kind: "cancelled"}` (the viewer backed
//! out), `{kind: "unavailable"}` (the host could not, e.g. the system
//! permission was refused).
//!
//! The host's part reaches every binding the same way: by default the
//! engine publishes `plugin.capability_request` events (`{requestId, method,
//! request}`) and waits for `plugin.capability_complete` (`{requestId,
//! result}`); a Rust embedder may install its own [`PluginCapabilityHost`].
//!
//! `reauthenticate` has its own entry, `plugin_native_invoke`: the host
//! collects the declared form itself and the engine calls one transient
//! operation of the same plugin with it, once, journaling neither the
//! payload nor the response.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use flare_im_plugin_protocol::manifest::{ClientPlatform, UiContributionKind};
use flare_im_plugin_protocol::ui::{
    ClientPlugin, NativeCapability, NativeParams, PaymentConfirmationOrder, UiActionTarget,
    UiDocumentSide, UiInput, UiLocationPrecision, UiLocationValue, UiPageTransition,
    UiRenderContext,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;

use super::{CapabilityApi, CapabilityDispatchResult, PluginCallFuture, PluginFileUploadPage};
use crate::api::IMClient;
use crate::application::commands::capability_host::{
    CapabilityConsentPrompt, CapabilityHostAnswer, CapturedFile, ConfirmationDriver,
    ConfirmationExchange, ConfirmationStep, ConsentDecision, DocumentCapturePrompt, FilePickPrompt,
    LocationFix, LocationPrompt, PaymentConfirmationError, PaymentConfirmationPrompt,
    PaymentSettled, PluginCapabilityHost, is_rejection,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::plugin_host::{EventCapabilityHost, HeldPaymentKey, PageContinuationOrigin};
use crate::events::{EventBus, PluginEvent, PublishOutcome, SdkEvent};
use crate::extension::capability::plugin_errors::{PLUGIN_REJECTED_KEY, plugin_rejection_code};

/// Largest payment proof the host may hand back (serialized).
const MAX_PAYMENT_PROOF_BYTES: usize = 4096;
/// Credentials one payment confirmation takes: after a refusal the host asks
/// again in the same panel, until the provider's refusal of the last one ends
/// it (a provider locks its own credential sooner).
const MAX_PAYMENT_ATTEMPTS: u32 = 5;

/// Link QR codes go through the app's trusted scan router. This bridge returns
/// a bounded text code, without making the host navigate or exposing a URL token.
fn valid_plugin_qr_text(text: &str) -> bool {
    let value = text.trim();
    !value.is_empty()
        && value.len() <= 2048
        && !text.chars().any(char::is_control)
        && !value.starts_with("//")
        && !value.split_once(':').is_some_and(|(scheme, _)| {
            scheme
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
        })
}


// ---------- Dispatch ----------

/// `plugin_capability_invoke` input. `capability`, `params` and `into` are
/// the native target a `plugin_ui_invoke` handed back (`{kind: "host",
/// target}`); `orderId` names the `confirmation` an operation result
/// carried.
/// For an `into`, the page form it belongs to: `page`, `arguments`, `data`
/// and `formValues` as the host shows them, like `plugin_file_upload`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CapabilityInvokeRequest {
    plugin_id: String,
    capability: NativeCapability,
    #[serde(default)]
    params: Option<NativeParams>,
    #[serde(default)]
    into: Option<String>,
    #[serde(default)]
    order_id: Option<String>,
    platform: ClientPlatform,
    #[serde(default)]
    locale: String,
    #[serde(default)]
    page: Option<PluginFileUploadPage>,
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    arguments: Option<Value>,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    form_values: Option<Value>,
    /// Stable id of the upload (retries reuse it); one is made when absent.
    #[serde(default)]
    command_id: Option<String>,
    #[serde(default)]
    user_gesture: bool,
}

fn invalid() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.plugin.invalid_ui_request")
}
fn unavailable() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::OperationNotSupported,
        "sdk.plugin.ui_action_unavailable",
    )
}
fn capability_unavailable() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::PermissionDenied,
        "sdk.plugin.native_capability_unavailable",
    )
}
fn order_expired() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        "sdk.plugin.payment_order_expired",
    )
}
fn session_required() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::NotConnected, "sdk.capability.session_required")
}
fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

/// A location fix truncated to `precision` ([`UiLocationValue::truncate`]):
/// a coarse fix to two decimals (about a kilometre) and an accuracy of at
/// least 1 000 m, a fine one to five decimals (about a metre). `None` for a
/// fix that is not one.
pub(crate) fn truncate_location(
    fix: &LocationFix,
    precision: UiLocationPrecision,
) -> Option<Value> {
    UiLocationValue::truncate(fix.latitude, fix.longitude, fix.accuracy_m, precision)
        .map(|value| json!(value))
}

/// Whether a JPEG carries nothing but image data before its scan: the JFIF
/// header (APP0 `JFIF\0`), an ICC profile (APP2 `ICC_PROFILE\0`), the Adobe
/// colour transform (APP14 `Adobe`), tables and the frame header, with 0xFF
/// fill bytes allowed before a marker. Any other segment (Exif or XMP in APP1,
/// MPF, IPTC, comments, ...), a truncated header or no scan at all is not a
/// stripped JPEG. A document photo must reach the plugin stripped; the kits
/// re-encode it and check it with the same rule (`flareJpegIsStripped`).
pub(crate) fn jpeg_is_stripped(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return false;
    }
    let mut at = 2;
    loop {
        if bytes.get(at) != Some(&0xFF) {
            return false;
        }
        while bytes.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let Some(&marker) = bytes.get(at + 1) else {
            return false;
        };
        if marker == 0xDA {
            return true;
        }
        let Some(head) = bytes.get(at + 2..at + 4) else {
            return false;
        };
        let length = usize::from(head[0]) << 8 | usize::from(head[1]);
        let Some(body) = bytes.get(at + 4..at + 2 + length).filter(|_| length >= 2) else {
            return false;
        };
        let allowed = match marker {
            0xE0 => body.starts_with(b"JFIF\0"),
            0xE2 => body.starts_with(b"ICC_PROFILE\0"),
            0xEE => body.starts_with(b"Adobe"),
            0xDB | 0xC4 | 0xCC | 0xDD => true,
            0xC0..=0xCF => !matches!(marker, 0xC4 | 0xC8 | 0xCC),
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 2 + length;
    }
}

impl CapabilityApi {
    /// Record the payment order in a successful result `data` of `plugin_id`
    /// for `user` ([`PaymentConfirmationOrder::from_result`]), the only way an
    /// order becomes one the engine confirms.
    pub(crate) fn record_payment_order(
        &self,
        user: Option<&str>,
        plugin_id: &str,
        page: Option<&str>,
        data: &Value,
    ) -> Option<PaymentConfirmationOrder> {
        let order = PaymentConfirmationOrder::from_result(plugin_id, data)?;
        if let Some(user) = user.filter(|user| !user.is_empty()) {
            self.plugin_host.capability_host.orders.record(
                HeldPaymentKey::new(&self.default_tenant_id, user, plugin_id, &order.order_id),
                order.clone(),
                page.map(str::to_owned),
                self.server_clock.now_ms(),
            );
        }
        Some(order)
    }

    /// The outcome of a plugin operation an action ran: `{kind: "operation",
    /// response}`, plus `confirmation` when the successful result asks the
    /// host to confirm a payment; the order is recorded for `user`
    /// ([`Self::record_payment_order`], with `page` when a page action ran
    /// it) and the host passes its `orderId` to `plugin_capability_invoke`.
    pub(crate) fn operation_outcome(
        &self,
        user: Option<&str>,
        plugin_id: &str,
        page: Option<&str>,
        response: &CapabilityDispatchResult,
    ) -> Value {
        let mut outcome = json!({"kind": "operation", "response": response});
        if response.success
            && let Some(order) = self.record_payment_order(user, plugin_id, page, &response.data)
        {
            outcome["confirmation"] = json!(order);
        }
        outcome
    }

    /// The host's part: an embedder's own host, else the event host on this
    /// session's bus. `None` without either.
    pub(crate) fn capability_host(&self) -> Option<Arc<dyn PluginCapabilityHost>> {
        let slot = &self.plugin_host.capability_host;
        slot.custom().or_else(|| {
            self.bus.clone().map(|bus| {
                Arc::new(EventCapabilityHost {
                    requests: Arc::clone(&slot.requests),
                    bus,
                }) as Arc<dyn PluginCapabilityHost>
            })
        })
    }

    /// `plugin_capability_invoke`: run a plugin host capability through the
    /// three allowlists (manifest, host profile, consent), the host's part
    /// and the engine's handling of its result (module docs). Called with a
    /// user gesture: the native target a `plugin_ui_invoke` handed back, or
    /// the `orderId` of the `confirmation` an operation result carried.
    ///
    /// Results: `{kind: "input", input, value}` (`{fileId}` for an upload,
    /// `{latitude, longitude, accuracyM, precision}` for a location),
    /// `{kind: "operation", response, confirmation?}`, `{kind: "host",
    /// capability}`, `{kind: "denied"}`, `{kind: "cancelled"}`, `{kind:
    /// "unavailable"}`. Errors: `sdk.plugin.invalid_ui_request` (a broken
    /// request or a host file that does not fit the input),
    /// `sdk.plugin.ui_action_unavailable` (no gesture, plugin or page not in
    /// the catalog, an order the engine did not record for this viewer and
    /// plugin, or whose operation is not one of the plugin's transient
    /// operations), `sdk.plugin.native_capability_unavailable` (not declared,
    /// not allowed by the host, not available yet, no payment provider),
    /// `sdk.plugin.payment_order_expired`, and the plugin's own failures.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_capability_invoke(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_capability_invoke_now(request, false, None))
    }

    /// `plugin_capability_invoke` for a web bundle's `host.capability`: a
    /// location fix needs no page input and comes back as `{kind:
    /// "location", location}`, and a confirmed payment answers with the
    /// order's operation result, never a page action's continuation.
    #[inline(never)]
    pub(crate) fn bundle_capability_invoke<'a>(
        &'a self,
        request: Value,
        session_id: Option<&'a str>,
    ) -> PluginCallFuture<'a> {
        Box::pin(self.plugin_capability_invoke_now(request, true, session_id))
    }

    async fn plugin_capability_invoke_now(
        &self,
        request: Value,
        bundle: bool,
        bundle_session: Option<&str>,
    ) -> Result<Value> {
        let request: CapabilityInvokeRequest =
            crate::domain::util::json::from_value(request).map_err(|_| invalid())?;
        if !valid_id(&request.plugin_id)
            || request.locale.len() > 64
            || request.into.as_deref().is_some_and(|id| !valid_id(id))
            || request.order_id.as_deref().is_some_and(|id| !valid_id(id))
            || request
                .command_id
                .as_deref()
                .is_some_and(|id| !valid_id(id))
            || request
                .conversation_id
                .as_deref()
                .is_some_and(|id| !valid_id(id))
        {
            return Err(invalid());
        }
        if !request.user_gesture {
            return Err(unavailable());
        }
        // The shape of the request: an order id for a payment confirmation
        // and nothing else; the declared target shape for everything else,
        // except that a bundle's location fix writes into no page input.
        let valid = match request.capability {
            NativeCapability::PaymentConfirmation => {
                request.params.is_none() && request.into.is_none() && request.order_id.is_some()
            }
            NativeCapability::LocationOnce if bundle => {
                request.into.is_none()
                    && matches!(request.params, Some(NativeParams::LocationOnce(_)))
            }
            NativeCapability::ScanCode => {
                bundle_session.is_some()
                    && request.params.is_none()
                    && request.into.is_none()
                    && request.order_id.is_none()
            }
            capability => {
                request.order_id.is_none()
                    && capability.accepts(request.params.as_ref(), request.into.as_deref())
            }
        };
        if !valid {
            return Err(invalid());
        }
        // A host-held media session is the second phase (rtcSession).
        if request.capability == NativeCapability::RtcSession {
            return Err(capability_unavailable());
        }
        self.session_guard
            .run_with_user(|user| async move {
                let user = user.ok_or_else(session_required)?;
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                let plugin = catalog
                    .plugins
                    .iter()
                    .find(|p| {
                        p.plugin_id == request.plugin_id
                            && p.extensions.platforms.contains(&request.platform)
                    })
                    .ok_or_else(unavailable)?;
                // Allowlists 1 and 2: the signed manifest declares it, the
                // host profile allows it.
                if !plugin
                    .extensions
                    .native_capabilities
                    .contains(&request.capability)
                    || !self.plugin_client().native.contains(&request.capability)
                {
                    return Err(capability_unavailable());
                }
                // Everything that needs no viewer is checked before asking.
                let order = match &request.order_id {
                    Some(order_id) => {
                        // Only an order this viewer received from this
                        // plugin through Core, and only behind a transient
                        // operation of the same plugin.
                        let (order, page) = self
                            .plugin_host
                            .capability_host
                            .orders
                            .get(&HeldPaymentKey::new(
                                &self.default_tenant_id,
                                &user,
                                &plugin.plugin_id,
                                order_id,
                            ))
                            .ok_or_else(unavailable)?;
                        if !crate::domain::util::is_under_namespace(
                            &order.operation,
                            &plugin.plugin_id,
                        ) || !plugin.operations.contains(&order.operation)
                            || !plugin.transient_operations.contains(&order.operation)
                            || plugin.query_operations.contains(&order.operation)
                        {
                            return Err(unavailable());
                        }
                        if !order.is_open(self.server_clock.now_ms()) {
                            return Err(order_expired());
                        }
                        // The credential goes to the deployment's payment
                        // provider; without one nothing is confirmed.
                        let provider = catalog
                            .payment_provider
                            .as_ref()
                            .filter(|provider| {
                                catalog.plugins.iter().any(|p| {
                                    p.plugin_id == provider.plugin_id
                                        && p.transient_operations.contains(&provider.operation)
                                        && crate::domain::util::is_under_namespace(
                                            &provider.operation,
                                            &p.plugin_id,
                                        )
                                })
                            })
                            .cloned()
                            .ok_or_else(capability_unavailable)?;
                        Some((order, page, provider))
                    }
                    None => None,
                };
                let (mut upload, location_input) = match request.into.as_deref() {
                    Some(into) if request.capability == NativeCapability::LocationOnce => {
                        let (_, input) =
                            self.resolve_into_input(&catalog, plugin, &request, &user, into)?;
                        (None, Some(input.id))
                    }
                    Some(into) => (
                        Some(self.upload_target(&catalog, plugin, &request, &user, into)?),
                        None,
                    ),
                    None => (None, None),
                };
                if let Some(target) = upload.as_mut() {
                    match request.capability {
                        NativeCapability::Camera if bundle => {
                            target.accept.retain(|mime| mime == "image/jpeg")
                        }
                        NativeCapability::SelectImage if bundle => {
                            target.accept.retain(|mime| mime.starts_with("image/"))
                        }
                        NativeCapability::Microphone => {
                            target.accept.retain(|mime| mime.starts_with("audio/"))
                        }
                        _ => {}
                    }
                    if target.accept.is_empty() {
                        return Err(capability_unavailable());
                    }
                }
                self.require_bundle_device_session(bundle_session)?;
                let host = self.capability_host().ok_or_else(capability_unavailable)?;
                // Allowlist 3: the viewer.
                if !self
                    .ensure_consent(
                        host.as_ref(),
                        &user,
                        plugin,
                        request.capability,
                        request.params.as_ref(),
                    )
                    .await?
                {
                    return Ok(json!({"kind": "denied"}));
                }
                self.require_bundle_device_session(bundle_session)?;
                match request.capability {
                    NativeCapability::ScanCode => {
                        let answer = host.scan_code(&plugin.plugin_id).await;
                        self.require_bundle_device_session(bundle_session)?;
                        Ok(match answer {
                            CapabilityHostAnswer::Done(text) if valid_plugin_qr_text(&text) => {
                                json!({"kind": "scan", "text": text, "format": "qr"})
                            }
                            CapabilityHostAnswer::Cancelled => json!({"kind": "cancelled"}),
                            _ => json!({"kind": "unavailable"}),
                        })
                    }
                    NativeCapability::PaymentConfirmation => {
                        let (order, page, provider) = order.ok_or_else(invalid)?;
                        self.confirm_payment(
                            host.as_ref(),
                            plugin,
                            PaymentCall {
                                order,
                                page,
                                provider: &provider,
                                request: &request,
                                user: &user,
                                bundle,
                            },
                        )
                        .await
                    }
                    NativeCapability::LocationOnce => {
                        let Some(NativeParams::LocationOnce(params)) = &request.params else {
                            return Err(invalid());
                        };
                        if !bundle && location_input.is_none() {
                            return Err(invalid());
                        }
                        let answer = host
                            .locate_once(LocationPrompt {
                                plugin_id: plugin.plugin_id.clone(),
                                precision: params.precision,
                            })
                            .await;
                        Ok(match answer {
                            CapabilityHostAnswer::Done(fix) => {
                                match (truncate_location(&fix, params.precision), location_input) {
                                    (Some(location), Some(input)) => {
                                        json!({"kind": "input", "input": input, "value": location})
                                    }
                                    (Some(location), None) => {
                                        json!({"kind": "location", "location": location})
                                    }
                                    (None, _) => json!({"kind": "unavailable"}),
                                }
                            }
                            CapabilityHostAnswer::Cancelled => json!({"kind": "cancelled"}),
                            CapabilityHostAnswer::Unavailable => json!({"kind": "unavailable"}),
                        })
                    }
                    capability => match upload {
                        Some(target) => {
                            let answer = match (capability, &request.params) {
                                (
                                    NativeCapability::DocumentCapture,
                                    Some(NativeParams::DocumentCapture(params)),
                                ) => {
                                    host.capture_document(DocumentCapturePrompt {
                                        plugin_id: plugin.plugin_id.clone(),
                                        side: params.side,
                                        accept: target.accept.clone(),
                                        max_bytes: target.max_bytes,
                                    })
                                    .await
                                }
                                (
                                    NativeCapability::SelectImage
                                    | NativeCapability::Camera
                                    | NativeCapability::Microphone
                                    | NativeCapability::SelectFile,
                                    _,
                                ) => {
                                    host.pick_file(FilePickPrompt {
                                        plugin_id: plugin.plugin_id.clone(),
                                        capability,
                                        accept: target.accept.clone(),
                                        max_bytes: target.max_bytes,
                                    })
                                    .await
                                }
                                _ => return Err(invalid()),
                            };
                            match answer {
                                CapabilityHostAnswer::Done(file) => {
                                    self.require_bundle_device_session(bundle_session)?;
                                    self.upload_into(&request, &target, capability, file).await
                                }
                                CapabilityHostAnswer::Cancelled => Ok(json!({"kind": "cancelled"})),
                                CapabilityHostAnswer::Unavailable => {
                                    Ok(json!({"kind": "unavailable"}))
                                }
                            }
                        }
                        // clipboardWrite or a pick without into:
                        // the host goes on with it.
                        None => Ok(json!({"kind": "host", "capability": capability})),
                    },
                }
            })
            .await
    }

    fn require_bundle_device_session(&self, session_id: Option<&str>) -> Result<()> {
        if let Some(id) = session_id
            && !self
                .plugin_host
                .bundles
                .sessions
                .with(id, |session| session.revoked().is_none())
                .unwrap_or(false)
        {
            return Err(unavailable());
        }
        Ok(())
    }

    /// The page input an `into` names: of a page of the same plugin, of a
    /// kind the capability writes, the same side for a document and the same
    /// precision for a location.
    fn resolve_into_input(
        &self,
        catalog: &flare_im_plugin_protocol::ui::UiCatalog,
        plugin: &ClientPlugin,
        request: &CapabilityInvokeRequest,
        user: &str,
        into: &str,
    ) -> Result<(PluginFileUploadPage, UiInput)> {
        let page = request.page.as_ref().ok_or_else(invalid)?;
        if page.plugin_id != plugin.plugin_id {
            return Err(invalid());
        }
        let context = UiRenderContext {
            tenant: &self.default_tenant_id,
            platform: request.platform,
            kind: UiContributionKind::Page,
            locale: &request.locale,
            viewer: user,
            now_ms: crate::extension::capability::ui_page::now_ms(),
        };
        let (_, contribution) = catalog
            .page(&page.plugin_id, &page.page, &context)
            .map_err(|_| unavailable())?;
        let input = contribution
            .schema
            .inputs
            .iter()
            .find(|input| input.id == into)
            .ok_or_else(invalid)?;
        if !request.capability.into_kinds().contains(&input.kind) {
            return Err(invalid());
        }
        let fits = match &request.params {
            Some(NativeParams::DocumentCapture(params)) => input.side == Some(params.side),
            Some(NativeParams::LocationOnce(params)) => input.precision == Some(params.precision),
            _ => true,
        };
        if !fits {
            return Err(invalid());
        }
        Ok((page.clone(), input.clone()))
    }

    /// The page input an `into` names ([`Self::resolve_into_input`]), with a
    /// declared private upload.
    fn upload_target(
        &self,
        catalog: &flare_im_plugin_protocol::ui::UiCatalog,
        plugin: &ClientPlugin,
        request: &CapabilityInvokeRequest,
        user: &str,
        into: &str,
    ) -> Result<UploadTarget> {
        let (page, input) = self.resolve_into_input(catalog, plugin, request, user, into)?;
        let file = input
            .file
            .as_ref()
            .filter(|file| file.is_valid())
            .ok_or_else(invalid)?;
        Ok(UploadTarget {
            page,
            input: into.to_owned(),
            accept: file.accept.clone(),
            max_bytes: file.max_bytes,
        })
    }

    /// Upload the host's file through the input's declared private upload
    /// ([`Self::plugin_file_upload`], which checks the page form again) and
    /// hand back its reference for the input.
    async fn upload_into(
        &self,
        request: &CapabilityInvokeRequest,
        target: &UploadTarget,
        capability: NativeCapability,
        file: CapturedFile,
    ) -> Result<Value> {
        let fits = !file.file_name.trim().is_empty()
            && file.file_name.chars().count() <= 255
            && !file
                .file_name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'))
            && target.accept.contains(&file.content_type)
            && !file.bytes.is_empty()
            && file.bytes.len() as u64 <= target.max_bytes;
        // A document photo reaches the plugin stripped of its metadata: the
        // kits re-encode it as a JPEG, so anything else is refused.
        let stripped = capability != NativeCapability::DocumentCapture
            || (file.content_type == "image/jpeg" && jpeg_is_stripped(&file.bytes));
        if !fits || !stripped {
            return Err(invalid());
        }
        let command_id = request
            .command_id
            .clone()
            .unwrap_or_else(|| format!("capability-{}", uuid::Uuid::new_v4()));
        let mut upload = json!({
            "page": target.page, "inputId": target.input, "platform": request.platform,
            "locale": request.locale, "fileName": file.file_name,
            "contentType": file.content_type, "bytes": file.bytes, "commandId": command_id,
        });
        for (key, value) in [
            (
                "conversationId",
                request.conversation_id.clone().map(Value::String),
            ),
            ("arguments", request.arguments.clone()),
            ("data", request.data.clone()),
            ("formValues", request.form_values.clone()),
        ] {
            if let Some(value) = value {
                upload[key] = value;
            }
        }
        let reference = self.plugin_file_upload(upload).await?;
        Ok(json!({"kind": "input", "input": target.input, "value": reference}))
    }

    /// Show the recorded order and take the host's proof; hand the proof to
    /// the payment provider, which answers with a one-time ticket bound to
    /// the order, the viewer and the plugin; and call the order's transient
    /// operation with `{orderId, ticket}` while the order is still open. When
    /// the order came from a page action with a continuation, that
    /// continuation runs once the transient operation succeeded, against its
    /// result, as it would have after the action's own operation (never for a
    /// bundle, which gets the operation's result).
    async fn confirm_payment(
        &self,
        host: &dyn PluginCapabilityHost,
        plugin: &ClientPlugin,
        call: PaymentCall<'_>,
    ) -> Result<Value> {
        let settled = PaymentSettled {
            plugin_id: plugin.plugin_id.clone(),
            order_id: call.order.order_id.clone(),
        };
        let mut exchange = HostConfirmation {
            api: self,
            host,
            plugin,
            call,
            refused: None,
            remaining: MAX_PAYMENT_ATTEMPTS,
            finished: false,
        };
        let outcome =
            if let Some(driver) = self.plugin_host.capability_host.confirmation_driver.get() {
                driver.confirm(&mut exchange).await
            } else {
                // Compatibility for hosts not yet migrated to commercial composition.
                loop {
                    match exchange.attempt(false).await {
                        Ok(ConfirmationStep::Refused) => continue,
                        Ok(ConfirmationStep::Finished(outcome)) => break Ok(outcome),
                        Err(error) => break Err(error),
                    }
                }
            };
        // Whatever came of it, a panel kept busy after its last answer closes.
        host.payment_settled(settled).await;
        outcome
    }
}

struct HostConfirmation<'a> {
    api: &'a CapabilityApi,
    host: &'a dyn PluginCapabilityHost,
    plugin: &'a ClientPlugin,
    call: PaymentCall<'a>,
    refused: Option<PaymentConfirmationError>,
    remaining: u32,
    finished: bool,
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl ConfirmationExchange for HostConfirmation<'_> {
    async fn attempt(&mut self, last: bool) -> Result<ConfirmationStep> {
        if self.finished || self.remaining == 0 {
            return Err(unavailable());
        }
        self.finished = true;
        self.remaining -= 1;
        let last = last || self.remaining == 0;
        let plugin = self.plugin;
        let order = &self.call.order;
        let page = &self.call.page;
        let provider = self.call.provider;
        let request = self.call.request;
        let user = self.call.user;
        let bundle = self.call.bundle;
        // The page that asked for the payment words its refusals.
        let asking = page.as_deref().and_then(|page| {
            plugin.extensions.contributions.iter().find(|c| {
                c.id == page
                    && c.kind == flare_im_plugin_protocol::manifest::UiContributionKind::Page
            })
        });
        let words = |code: &str| asking.and_then(|c| c.schema.refusal_text(code, &request.locale));
        let worded = |outcome: Value| match asking {
            Some(c) => super::page::refusal_words(&c.schema, &request.locale, outcome),
            None => outcome,
        };
        let conversation = request.conversation_id.as_deref();
        let tenant = Some(self.api.default_tenant_id.as_str());
        let ticket = {
            let answer = self
                .host
                .confirm_payment(PaymentConfirmationPrompt {
                    plugin_id: plugin.plugin_id.clone(),
                    order: order.clone(),
                    error: self.refused.take(),
                })
                .await;
            let proof = match answer {
                CapabilityHostAnswer::Done(proof) => proof,
                CapabilityHostAnswer::Cancelled => {
                    return Ok(ConfirmationStep::Finished(json!({"kind": "cancelled"})));
                }
                CapabilityHostAnswer::Unavailable => {
                    return Ok(ConfirmationStep::Finished(json!({"kind": "unavailable"})));
                }
            };
            if serde_json::to_vec(&proof)
                .map_or(true, |bytes| bytes.len() > MAX_PAYMENT_PROOF_BYTES)
            {
                return Err(invalid());
            }
            // The viewer may have taken longer than the order lives.
            if !order.is_open(self.api.server_clock.now_ms()) {
                return Err(order_expired());
            }
            // The credential reaches the provider only (`PaymentTicketRequest`).
            // The provider's refusal of it (a wrong password) goes back to the
            // host's panel for another try; the last one ends the confirmation.

            match self
                .api
                .dispatch_with(
                    &provider.operation,
                    json!({
                        "pluginId": plugin.plugin_id, "orderId": order.order_id,
                        "amount": order.amount, "currency": order.currency, "payee": order.payee,
                        "expiresAtMs": order.expires_at_ms, "confirmation": proof,
                    }),
                    conversation,
                    tenant,
                    Some(user),
                    None,
                )
                .await
            {
                Ok(response) if response.success => response
                    .data
                    .get("ticket")
                    .and_then(Value::as_str)
                    .filter(|ticket| flare_im_plugin_protocol::ui::PaymentTicket::is_valid(ticket))
                    .map(str::to_owned)
                    .ok_or_else(unavailable)?,
                Ok(response) if last => {
                    return Ok(ConfirmationStep::Finished(worded(
                        json!({"kind": "operation", "response": response}),
                    )));
                }
                Ok(response) => {
                    self.refused = Some(PaymentConfirmationError::rejected(
                        response.data.get("errorCode").and_then(Value::as_str),
                        words,
                    ));
                    self.finished = false;
                    return Ok(ConfirmationStep::Refused);
                }
                Err(error) if !last && is_rejection(&error) => {
                    self.refused = Some(PaymentConfirmationError::rejected(
                        plugin_rejection_code(&error),
                        words,
                    ));
                    self.finished = false;
                    return Ok(ConfirmationStep::Refused);
                }
                Err(error) => {
                    self.api
                        .after_plugin_error(&error, &provider.plugin_id)
                        .await;
                    return Err(error);
                }
            }
        };
        let response = match self
            .api
            .dispatch_with(
                &order.operation,
                json!({"orderId": order.order_id, "ticket": ticket}),
                conversation,
                tenant,
                Some(user),
                None,
            )
            .await
        {
            Ok(response) => response,
            Err(error) => {
                self.api.after_plugin_error(&error, &plugin.plugin_id).await;
                return Err(error);
            }
        };
        if response.success {
            let key = HeldPaymentKey::new(
                &self.api.default_tenant_id,
                user,
                &plugin.plugin_id,
                &order.order_id,
            );
            self.api.plugin_host.capability_host.orders.paid(&key);
            if !bundle
                && let Some((origin, continuation)) = self
                    .api
                    .plugin_host
                    .capability_host
                    .payments
                    .take(&key, self.api.server_clock.now_ms())
            {
                // The viewer may have spent longer in the sheet than the
                // catalog read before it lives (Core grants it a minute): the
                // paid order's continuation reads a current one, or a payment
                // goes through and its follow-up is refused as unavailable.
                let (_, current) = self.api.fetch_plugin_ui_catalog().await?;
                return self
                    .api
                    .continue_page_action(
                        &current,
                        &origin,
                        Some(user),
                        response,
                        Some(continuation),
                    )
                    .await
                    .map(ConfirmationStep::Finished);
            }
        }
        Ok(ConfirmationStep::Finished(worded(
            self.api
                .operation_outcome(Some(user), &plugin.plugin_id, None, &response),
        )))
    }
}

/// A payment confirmation's recorded order and where its credential goes.
struct PaymentCall<'a> {
    order: PaymentConfirmationOrder,
    /// The page of the order's plugin whose action asked for it, if known.
    page: Option<String>,
    provider: &'a flare_im_plugin_protocol::ui::UiPaymentProvider,
    request: &'a CapabilityInvokeRequest,
    user: &'a str,
    bundle: bool,
}

/// Where a captured file goes: a page input and its upload declaration.
struct UploadTarget {
    page: PluginFileUploadPage,
    input: String,
    accept: Vec<String>,
    max_bytes: u64,
}

/// `plugin.capability_complete` input.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CapabilityCompletion {
    request_id: u64,
    #[serde(default)]
    result: Value,
}

impl IMClient {
    /// `plugin.capability_complete`: `{requestId, result}`, the host's answer
    /// to a `plugin.capability_request` event (the result shapes are on
    /// [`EventCapabilityHost`]). Refused with
    /// `sdk.plugin.capability_request_unknown` when that request is no
    /// longer waiting (answered, timed out, or its session ended).
    pub async fn complete_plugin_capability_request(&self, request: Value) -> Result<()> {
        let completion: CapabilityCompletion =
            crate::domain::util::json::from_value(request).map_err(|_| invalid())?;
        let slot = self.inner.read().await.plugin_host.clone();
        if slot
            .capability_host
            .requests
            .complete(completion.request_id, completion.result)
        {
            Ok(())
        } else {
            Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.plugin.capability_request_unknown",
            ))
        }
    }

    /// Install a Rust host for plugin capabilities instead of the
    /// `plugin.capability_request` events (`None` goes back to the events).
    /// It lasts across sessions, like the host profile.
    pub async fn set_plugin_capability_host(&self, host: Option<Arc<dyn PluginCapabilityHost>>) {
        let slot = self.inner.read().await.plugin_host.clone();
        slot.capability_host.set(host);
    }
}

// ---------- The reauthenticate flow ----------
//
// One-use native authentication flow dispatch (`plugin_native_invoke`). No
// payload or response is journaled.

/// The session the host believes it acts for; checked against the engine's.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NativeInvokeSession {
    tenant_id: String,
    user_id: String,
}
/// `plugin_native_invoke` input.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NativeInvokeRequest {
    plugin_id: String,
    page: Option<String>,
    contribution_id: Option<String>,
    action_id: String,
    platform: ClientPlatform,
    expected_user_id: String,
    #[serde(rename = "_session")]
    session: NativeInvokeSession,
    operation: String,
    payload: Value,
    conversation_id: Option<String>,
}
fn denied() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::PermissionDenied,
        "sdk.plugin.native_action_unavailable",
    )
}
fn has_command_id(value: &Value) -> bool {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(object) => {
                if object
                    .keys()
                    .any(|key| matches!(key.as_str(), "commandId" | "command_id"))
                {
                    return true;
                }
                pending.extend(object.values());
            }
            Value::Array(values) => pending.extend(values),
            _ => {}
        }
    }
    false
}
impl CapabilityApi {
    /// Dispatch a same-provider operation explicitly admitted as transient by the
    /// current server catalog and a declared reauthenticate native action. Never
    /// calls the page command machinery or stores raw credentials/proofs.
    pub async fn plugin_native_invoke(&self, value: Value) -> Result<Value> {
        if serde_json::to_vec(&value).map_err(|_| denied())?.len() > 65536 {
            return Err(denied());
        }
        let request: NativeInvokeRequest = serde_json::from_value(value).map_err(|_| denied())?;
        if !valid_id(&request.plugin_id)
            || !valid_id(&request.action_id)
            || !valid_id(&request.operation)
            || request.page.is_some() == request.contribution_id.is_some()
            || request
                .page
                .as_deref()
                .or(request.contribution_id.as_deref())
                .is_none_or(|id| !valid_id(id))
            || !request.payload.is_object()
            || has_command_id(&request.payload)
            || request
                .conversation_id
                .as_deref()
                .is_some_and(|id| !flare_im_plugin_protocol::resource::valid_resource_id(id))
        {
            return Err(denied());
        }
        self.session_guard
            .run_with_user(|viewer| async move {
                let viewer = viewer.ok_or_else(denied)?;
                if request.expected_user_id != viewer
                    || request.session.user_id != viewer
                    || request.session.tenant_id != self.default_tenant_id
                {
                    return Err(denied());
                }
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                let source = request
                    .page
                    .as_deref()
                    .or(request.contribution_id.as_deref())
                    .ok_or_else(denied)?;
                let target = catalog
                    .action(
                        &self.default_tenant_id,
                        &request.plugin_id,
                        source,
                        &request.action_id,
                        request.platform,
                        &[NativeCapability::Reauthenticate].into(),
                        true,
                        crate::extension::capability::ui_page::now_ms(),
                    )
                    .map_err(|_| denied())?;
                if !matches!(
                    target,
                    UiActionTarget::Native {
                        capability: NativeCapability::Reauthenticate,
                        ..
                    }
                ) {
                    return Err(denied());
                }
                let plugin = catalog
                    .plugins
                    .iter()
                    .find(|plugin| plugin.plugin_id == request.plugin_id)
                    .ok_or_else(denied)?;
                if request.page.is_some()
                    && !plugin
                        .extensions
                        .contributions
                        .iter()
                        .any(|entry| entry.id == source && entry.kind == UiContributionKind::Page)
                {
                    return Err(denied());
                }
                if !plugin.operations.contains(&request.operation)
                    || !plugin.transient_operations.contains(&request.operation)
                    || plugin.query_operations.contains(&request.operation)
                {
                    return Err(denied());
                }
                let mut ephemeral = self.clone();
                ephemeral.http = self.http.as_ref().map(|http| http.without_retries());
                let response = ephemeral
                    .dispatch_with(
                        &request.operation,
                        request.payload,
                        request.conversation_id.as_deref(),
                        Some(&self.default_tenant_id),
                        Some(&viewer),
                        None,
                    )
                    .await?;
                if response.plugin_id != request.plugin_id {
                    return Err(denied());
                }
                serde_json::to_value(response).map_err(|_| denied())
            })
            .await
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_coarse_fix_is_about_a_kilometre_and_a_fine_one_about_a_metre() {
        let fix = LocationFix {
            latitude: 31.230_416_7,
            longitude: 121.473_701_9,
            accuracy_m: Some(12.4),
        };
        assert_eq!(
            truncate_location(&fix, UiLocationPrecision::Coarse).unwrap(),
            json!({"latitude": 31.23, "longitude": 121.47, "accuracyM": 1000.0, "precision": "coarse"})
        );
        assert_eq!(
            truncate_location(&fix, UiLocationPrecision::Fine).unwrap(),
            json!({"latitude": 31.23042, "longitude": 121.4737, "accuracyM": 12.0, "precision": "fine"})
        );
        for bad in [
            LocationFix {
                latitude: 91.0,
                longitude: 0.0,
                accuracy_m: None,
            },
            LocationFix {
                latitude: f64::NAN,
                longitude: 0.0,
                accuracy_m: None,
            },
            LocationFix {
                latitude: 0.0,
                longitude: 0.0,
                accuracy_m: Some(-1.0),
            },
        ] {
            assert!(truncate_location(&bad, UiLocationPrecision::Fine).is_none());
        }
    }

    /// The kits' shared vectors (flare-im-design spec/capability-ui-vectors.json,
    /// `jpegStripped`), so the kits' check and the engine's stay one rule.
    #[test]
    fn only_a_jpeg_with_image_data_alone_is_stripped() {
        fn hex(text: &str) -> Vec<u8> {
            (0..text.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
                .collect()
        }
        let jfif = "FFE000104A46494600010100000100010000";
        let tables = "FFDB0004AAAAFFC0000500AAAAFFC4000400AA";
        let scan = "FFDA0002FFD9";
        let cases = [
            (format!("FFD8{jfif}{tables}{scan}"), true),
            // Fill bytes before a marker.
            (format!("FFD8FFFF{jfif}FFFF{tables}FFFF{scan}"), true),
            // An ICC profile and the Adobe segment are colour, not metadata.
            (
                format!("FFD8{jfif}FFE2000E4943435F50524F46494C4500{tables}{scan}"),
                true,
            ),
            (format!("FFD8FFEE000741646F6265{tables}{scan}"), true),
            // Exif, XMP, MPF, IPTC and comments are refused, before or after the tables.
            (
                format!("FFD8{jfif}FFE10008457869660000{tables}{scan}"),
                false,
            ),
            (
                format!("FFD8{jfif}{tables}FFE1000A687474703A2F2F6E73{scan}"),
                false,
            ),
            (
                format!("FFD8{jfif}FFE200084D5046000000{tables}{scan}"),
                false,
            ),
            (format!("FFD8{jfif}FFED00045043{tables}{scan}"), false),
            (format!("FFD8{jfif}FFFE0004AAAA{tables}{scan}"), false),
            // An APP0 that is not JFIF, a truncated header, no scan, not a JPEG.
            (format!("FFD8FFE000064A465858{tables}{scan}"), false),
            (format!("FFD8{jfif}FFDB0010AAAA"), false),
            (format!("FFD8{jfif}{tables}"), false),
            ("89504E470D0A1A0A".to_owned(), false),
            (String::new(), false),
        ];
        for (bytes, stripped) in cases {
            assert_eq!(jpeg_is_stripped(&hex(&bytes)), stripped, "{bytes}");
        }
    }
}
