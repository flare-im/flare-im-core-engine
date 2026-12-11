//! The host's plugin UI profile: the design-kit vocabulary that renders
//! plugin views, the native capabilities the app allows, and the web bundle
//! runtime it offers.
//!
//! The engine reads every catalog with the vocabulary made of it
//! ([`PluginClient::vocabulary`]), sends Core the descriptor made of it with
//! every catalog read ([`PluginClient::descriptor`]), and takes the native
//! allowlist of every action from it. Hosts never pass an allowlist with a
//! request.
//!
//! The profile belongs to the host, not to a sign-in: it is kept in a slot
//! the client hands every session's `CapabilityApi`, so a host sets
//! it once after `init`, before or after login.
use std::collections::BTreeSet;
use std::sync::{PoisonError, RwLock};

use flare_im_plugin_sdk_protocol::manifest::{ClientPlatform, SealedKind};
use flare_im_plugin_sdk_protocol::ui::{
    BundleRuntime, ClientUiDescriptor, NativeCapability, UiVocabulary, base_vocabulary,
    engine_vocabulary,
};
use serde::Deserialize;
use serde_json::Value;

use crate::error::{CoreSdkError, ErrorCode, Result};

/// `plugin.set_host_profile` input.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PluginHostProfile {
    /// The design kit rendering plugin views (`flutter` on a Flutter app,
    /// whatever the device): Core keys `minClient` floors by it.
    pub platform: ClientPlatform,
    /// The kit's `PLUGIN_UI_VOCABULARY`.
    pub kit_vocabulary: UiVocabulary,
    /// Native capabilities the app lets plugins ask for. Names this engine
    /// does not know are ignored: it could not run them anyway.
    #[serde(default)]
    pub native_allowlist: BTreeSet<String>,
    #[serde(default)]
    pub sealed_kinds: BTreeSet<SealedKind>,
    #[serde(default)]
    pub protected_viewer: bool,
    #[serde(default)]
    pub flow_modal_stack: bool,
    /// The web bundle runtime, when the host has one.
    #[serde(default)]
    pub bundle_runtime: Option<BundleRuntime>,
}

/// The application identity the descriptor carries: the build and
/// distribution the update center already reports
/// ([`crate::runtime::assembler::device_config::SdkConfig`] `app`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AppIdentity {
    pub build: Option<u64>,
    pub distribution: Option<String>,
}

/// Where the host's profile lives across sessions.
#[derive(Default)]
pub(crate) struct PluginHostSlot {
    profile: RwLock<Option<PluginHostProfile>>,
    /// The host's part of plugin capabilities: requests waiting for
    /// `plugin.capability_complete`, and an embedder's own host.
    pub capability_host: crate::runtime::extension::host::CapabilityHostSlot,
    /// Open web bundle pages and the bundle cache.
    pub bundles: crate::extension::capability::bundle::BundleSlot,
    /// The private files plugins uploaded through this engine.
    pub uploads: crate::runtime::extension::host::PluginUploads,
    /// The upload session of each displayed plugin page.
    pub file_sessions: crate::application::commands::PluginFileSessions,
    file_http: RwLock<Option<PluginFileHttp>>,
}

#[derive(Clone)]
struct PluginFileHttp {
    transport: crate::infrastructure::transport::HttpClient,
    service_http: crate::domain::config::port::ServiceHttp,
    route_id: String,
}

impl PluginHostSlot {
    pub(crate) fn set_file_route(
        &self,
        transport: crate::infrastructure::transport::HttpClient,
        service_http: crate::domain::config::port::ServiceHttp,
        route_id: &str,
    ) {
        *self
            .file_http
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(PluginFileHttp {
            transport: transport.without_request_context(),
            service_http,
            route_id: route_id.to_owned(),
        });
    }

    pub fn file_http(&self) -> Option<(crate::infrastructure::transport::HttpClient, String)> {
        let binding = self
            .file_http
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let base = binding.service_http.route_base(&binding.route_id).ok()?;
        Some((binding.transport, base))
    }

    /// Keep `profile`; whether it differs from the one kept before.
    pub fn set(&self, profile: PluginHostProfile) -> bool {
        let mut slot = self.profile.write().unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref() == Some(&profile) {
            return false;
        }
        *slot = Some(profile);
        true
    }

    pub fn profile(&self) -> Option<PluginHostProfile> {
        self.profile
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// What the engine reads catalogs with and tells Core, from one profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginClient {
    /// Engine ∩ kit, with `native` also ∩ the allowlist.
    pub vocabulary: UiVocabulary,
    /// [`Self::vocabulary`]'s `native` as capabilities: what actions may target.
    pub native: BTreeSet<NativeCapability>,
    pub descriptor: ClientUiDescriptor,
}

impl PluginClient {
    /// The client of `profile`. Without one the host is taken to render
    /// vocabulary version 1 ([`base_vocabulary`]), what every kit rendered
    /// before profiles existed, with no native capability and no web bundle
    /// runtime: nothing the host has not declared is reported.
    pub fn of(
        profile: Option<&PluginHostProfile>,
        identity: &AppIdentity,
        bundle_delivery: bool,
    ) -> Self {
        let engine = engine_vocabulary();
        let (platform, vocabulary, bundle) = match profile {
            Some(profile) => {
                let allowlist = NativeCapability::ALL
                    .iter()
                    .copied()
                    .filter(|c| profile.native_allowlist.contains(c.name()))
                    .collect();
                (
                    profile.platform,
                    engine.for_host(Some(&profile.kit_vocabulary), &allowlist),
                    if bundle_delivery {
                        profile.bundle_runtime.clone()
                    } else {
                        None
                    },
                )
            }
            None => (
                device_platform(),
                engine.for_host(Some(&base_vocabulary()), &BTreeSet::new()),
                None,
            ),
        };
        let native = NativeCapability::ALL
            .iter()
            .copied()
            .filter(|c| vocabulary.native.contains(c.name()))
            .collect();
        let descriptor = ClientUiDescriptor::new(
            &vocabulary,
            platform,
            identity.build.unwrap_or(0).min(i64::MAX as u64),
            distribution(identity.distribution.as_deref()),
            bundle,
        );
        Self {
            vocabulary,
            native,
            descriptor,
        }
    }
}

/// The plugin platform of this device when the host has not said which kit
/// renders: a browser is `web`, a desktop build `tauri`.
fn device_platform() -> ClientPlatform {
    if cfg!(target_arch = "wasm32") {
        return ClientPlatform::Web;
    }
    if cfg!(target_env = "ohos") {
        return ClientPlatform::Harmonyos;
    }
    match std::env::consts::OS {
        "ios" => ClientPlatform::Ios,
        "android" => ClientPlatform::Android,
        _ => ClientPlatform::Tauri,
    }
}

/// The distribution as a descriptor channel (`[a-z0-9._-]{1,32}`): lowercased,
/// other characters left out, `unknown` when nothing is left.
fn distribution(configured: Option<&str>) -> String {
    let channel: String = configured
        .unwrap_or_default()
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        .take(32)
        .collect();
    if channel.is_empty() {
        "unknown".to_owned()
    } else {
        channel
    }
}

fn invalid_profile() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.plugin.invalid_ui_request")
}

/// Read and check a `plugin.set_host_profile` input: a valid kit vocabulary
/// and a descriptor Core accepts ([`ClientUiDescriptor::validate`]).
pub(crate) fn parse_profile(request: Value, identity: &AppIdentity) -> Result<PluginHostProfile> {
    let profile: PluginHostProfile =
        crate::domain::content::policy::json::from_value(request).map_err(|_| invalid_profile())?;
    profile
        .kit_vocabulary
        .validate()
        .map_err(|_| invalid_profile())?;
    let declared = PluginClient::of(Some(&profile), identity, true).descriptor;
    declared.validate().map_err(|_| invalid_profile())?;
    Ok(profile)
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/extension/host/profile/tests.rs"]
mod tests;
