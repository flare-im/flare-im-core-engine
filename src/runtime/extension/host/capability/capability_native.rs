//! Generic dispatch of plugin host capabilities (`plugin_capability_invoke`):
//! the three allowlists, the host's part, and what the engine does with its
//! result. No plugin is known here; capabilities are named for what they do.
//!
//! A capability runs only when all three allow it:
//! 1. the plugin's signed manifest declares it (`clientExtensions.nativeCapabilities`,
//!    as the app-approved catalog carries it);
//! 2. the host profile allows it (`plugin.set_host_profile` `nativeAllowlist`);
//! 3. the viewer consents ([`crate::runtime::extension::host::capability::consent`]; none asked for `clipboardWrite`,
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
//!   ([`flare_im_plugin_sdk_protocol::ui::UiLocationValue::truncate`]), comes back for the `location` input of
//!   the same precision its `into` names: `{kind: "input", input, value:
//!   {latitude, longitude, accuracyM, precision}}`.
//! - `clipboardWrite`, `microphone`, and a pick without `into`: nothing for
//!   the engine to do; `{kind: "host", capability}` tells the host to go on.
//!
//! Every outcome is a value except a broken request:
//! `{kind: "denied"}` (no consent), `{kind: "cancelled"}` (the viewer backed
//! out), `{kind: "unavailable"}` (the host could not, e.g. the system
//! permission was refused).
//!
//! The host's part reaches every binding the same way: by default the
//! engine publishes `plugin.capability_request` events (`{requestId, method,
//! request}`) and waits for `plugin.capability_complete` (`{requestId,
//! result}`); a Rust embedder may install its own [`PluginCapabilityHost`].
//!
use std::sync::Arc;

use flare_im_plugin_sdk_protocol::manifest::{ClientPlatform, UiContributionKind};
use flare_im_plugin_sdk_protocol::ui::{
    ClientPlugin, NativeCapability, NativeParams, UiActionTarget, UiDocumentSide, UiInput,
    UiRenderContext,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::application::commands::extension::capability_host::{
    CapabilityHostAnswer, CapturedFile, DocumentCapturePrompt, FilePickPrompt, LocationPrompt,
    PluginCapabilityHost, jpeg_is_stripped, truncate_location, valid_plugin_qr_text,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::extension::host::EventCapabilityHost;
use crate::runtime::extension::host::capability::{
    CapabilityApi, PluginCallFuture, PluginFileUploadPage,
};
use crate::runtime::session::ClientRuntime;

/// `plugin_capability_invoke` input. `capability`, `params` and `into` are
/// the native target a `plugin_ui_invoke` handed back (`{kind: "host",
/// target}`).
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
pub(super) fn session_required() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::NotConnected, "sdk.capability.session_required")
}
fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

fn validate_capability_request(
    request: &CapabilityInvokeRequest,
    bundle: bool,
    bundle_session: Option<&str>,
) -> Result<()> {
    if !valid_id(&request.plugin_id)
        || request.locale.len() > 64
        || request.into.as_deref().is_some_and(|id| !valid_id(id))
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
    if bundle && request.into.is_some() {
        return Err(invalid());
    }
    let valid = match request.capability {
        NativeCapability::LocationOnce if bundle => {
            request.into.is_none() && matches!(request.params, Some(NativeParams::LocationOnce(_)))
        }
        NativeCapability::ScanCode => {
            bundle_session.is_some() && request.params.is_none() && request.into.is_none()
        }
        capability => capability.accepts(request.params.as_ref(), request.into.as_deref()),
    };
    if !valid {
        return Err(invalid());
    }
    // A host-held media session is the second phase (rtcSession).
    if matches!(
        request.capability,
        NativeCapability::RtcSession | NativeCapability::Reauthenticate
    ) {
        return Err(capability_unavailable());
    }
    Ok(())
}

async fn locate_for_capability(
    host: &dyn PluginCapabilityHost,
    plugin: &ClientPlugin,
    request: &CapabilityInvokeRequest,
    bundle: bool,
    location_input: Option<String>,
) -> Result<Value> {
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

impl CapabilityApi {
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
    /// user gesture with the native target a `plugin_ui_invoke` handed back.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_capability_invoke(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_capability_invoke_now(request, false, None))
    }

    /// `plugin_capability_invoke` for a web bundle's `host.capability`: a
    /// location fix needs no page input and comes back as `{kind: "location", location}`.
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
            crate::domain::content::policy::json::from_value(request).map_err(|_| invalid())?;
        validate_capability_request(&request, bundle, bundle_session)?;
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
                let (upload, location_input) =
                    self.resolve_capability_target(&catalog, plugin, &request, &user)?;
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
                    NativeCapability::LocationOnce => {
                        locate_for_capability(
                            host.as_ref(),
                            plugin,
                            &request,
                            bundle,
                            location_input,
                        )
                        .await
                    }
                    capability => match upload {
                        Some(target) => {
                            self.capture_for_upload(
                                host.as_ref(),
                                plugin,
                                &request,
                                bundle_session,
                                capability,
                                &target,
                            )
                            .await
                        }
                        // clipboardWrite or a pick without into:
                        // the host goes on with it.
                        None => Ok(json!({"kind": "host", "capability": capability})),
                    },
                }
            })
            .await
    }

    fn resolve_capability_target(
        &self,
        catalog: &flare_im_plugin_sdk_protocol::ui::UiCatalog,
        plugin: &ClientPlugin,
        request: &CapabilityInvokeRequest,
        user: &str,
    ) -> Result<(Option<UploadTarget>, Option<String>)> {
        let (mut upload, location_input) = match request.into.as_deref() {
            Some(into) if request.capability == NativeCapability::LocationOnce => {
                let (_, input) = self.resolve_into_input(catalog, plugin, request, user, into)?;
                (None, Some(input.id))
            }
            Some(into) => (
                Some(self.upload_target(catalog, plugin, request, user, into)?),
                None,
            ),
            None => (None, None),
        };
        if let Some(target) = upload.as_mut() {
            if request.capability == NativeCapability::Microphone {
                target.accept.retain(|mime| mime.starts_with("audio/"));
            }
            if target.accept.is_empty() {
                return Err(capability_unavailable());
            }
        }
        Ok((upload, location_input))
    }

    async fn capture_for_upload(
        &self,
        host: &dyn PluginCapabilityHost,
        plugin: &ClientPlugin,
        request: &CapabilityInvokeRequest,
        bundle_session: Option<&str>,
        capability: NativeCapability,
        target: &UploadTarget,
    ) -> Result<Value> {
        let answer = match capability {
            NativeCapability::DocumentCapture => {
                host.capture_document(DocumentCapturePrompt {
                    plugin_id: plugin.plugin_id.clone(),
                    side: target.side.ok_or_else(invalid)?,
                    accept: target.accept.clone(),
                    max_bytes: target.max_bytes,
                })
                .await
            }
            NativeCapability::SelectImage
            | NativeCapability::Camera
            | NativeCapability::Microphone
            | NativeCapability::SelectFile => {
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
                self.upload_into(request, target, capability, file).await
            }
            CapabilityHostAnswer::Cancelled => Ok(json!({"kind": "cancelled"})),
            CapabilityHostAnswer::Unavailable => Ok(json!({"kind": "unavailable"})),
        }
    }

    pub(super) fn require_bundle_device_session(&self, session_id: Option<&str>) -> Result<()> {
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
        catalog: &flare_im_plugin_sdk_protocol::ui::UiCatalog,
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
            app: &self.default_app_id,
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
        catalog: &flare_im_plugin_sdk_protocol::ui::UiCatalog,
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
            side: input.side,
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
}

struct UploadTarget {
    page: PluginFileUploadPage,
    input: String,
    accept: Vec<String>,
    max_bytes: u64,
    side: Option<flare_im_plugin_sdk_protocol::ui::UiDocumentSide>,
}

/// `plugin.capability_complete` input.
impl ClientRuntime {
    /// `plugin.capability_complete`: `{requestId, result}`, the host's answer
    /// to a `plugin.capability_request` event (the result shapes are on
    /// [`EventCapabilityHost`]). Refused with
    /// `sdk.plugin.capability_request_unknown` when that request is no
    /// longer waiting (answered, timed out, or its session ended).
    pub async fn complete_plugin_capability_request(&self, request: Value) -> Result<()> {
        let mut request = crate::runtime::extension::host::capability_host::HostReply(request);
        let fields = request.0.as_object_mut().ok_or_else(invalid)?;
        if fields
            .keys()
            .any(|key| !matches!(key.as_str(), "requestId" | "result"))
        {
            return Err(invalid());
        }
        let request_id = fields
            .get("requestId")
            .and_then(Value::as_u64)
            .ok_or_else(invalid)?;
        let slot = self.plugin_host_slot().await;
        let result = fields.remove("result").unwrap_or_default();
        if slot.capability_host.requests.complete(request_id, result) {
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
        let slot = self.plugin_host_slot().await;
        slot.capability_host.set(host);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_native_unit_tests.rs"]
mod tests;
