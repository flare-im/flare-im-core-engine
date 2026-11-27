//! 插件用宿主能力时宿主要做的那一份：征得同意、拍证件、选文件、扫码、确认支付、定位。
//! 每个宿主实现一次 [`PluginCapabilityHost`]，对所有插件都一样。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use flare_im_plugin_protocol::ui::{
    ClientPlugin, NativeCapability, NativeParams, PaymentConfirmationOrder, UiDocumentSide,
    UiLocationPrecision, UiLocationValue,
};

use crate::error::{CoreSdkError, Result};
use crate::extension::capability::plugin_errors::PLUGIN_REJECTED_KEY;

/// What the host did with a request.
#[derive(Debug, Clone, PartialEq)]
pub enum CapabilityHostAnswer<T> {
    Done(T),
    /// The viewer backed out.
    Cancelled,
    /// The host could not: no such hardware, the system permission refused,
    /// no answer.
    Unavailable,
}

/// The viewer's answer to the consent question (Kit
/// `FlareCapabilityConsent`), on the wire `{decision: "once" | "always" |
/// "deny"}`. Only `Always` is kept; `Once` lets this request through and the
/// next one asks again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConsentDecision {
    Once,
    Always,
    Deny,
}

/// The consent question (Kit `FlareCapabilityConsent`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityConsentPrompt {
    pub plugin_id: String,
    pub plugin_version: String,
    pub capability: NativeCapability,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<NativeParams>,
}

/// Frame, compress and strip one side of an identity document (Kit
/// `FlareDocumentCapture`). The file must be one of `accept` and at most
/// `maxBytes`, with no EXIF.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentCapturePrompt {
    pub plugin_id: String,
    pub side: UiDocumentSide,
    pub accept: Vec<String>,
    pub max_bytes: u64,
}

/// Pick a file: `selectImage` (photo library), `camera` (take a photo) or
/// `selectFile`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePickPrompt {
    pub plugin_id: String,
    pub capability: NativeCapability,
    pub accept: Vec<String>,
    pub max_bytes: u64,
}

/// Show the order (Kit `FlarePaymentConfirmation`, from the order's fields
/// only: the order as the engine recorded it), collect the viewer's payment
/// credential, and hand it back. The engine gives it to the payment
/// provider only, never to the plugin whose order it is.
///
/// After answering with a proof the host keeps the panel busy (every key
/// locked, no way out): the engine either asks again for the same order with
/// `error` (the provider refused that credential; the host shows why in the
/// same panel and unlocks it) or ends it with
/// [`PluginCapabilityHost::payment_settled`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentConfirmationPrompt {
    pub plugin_id: String,
    pub order: PaymentConfirmationOrder,
    /// Why the provider refused the credential last given for this order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<PaymentConfirmationError>,
}

/// The provider's refusal of a payment credential, as hosts word plugin
/// failures: the `sdk.plugin.*` key and the provider's own code under it
/// (`PAYMENT_PASSWORD_INVALID`, ...) when it gave one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentConfirmationError {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The words the page that asked for the payment gives `code`
    /// ([`flare_im_plugin_protocol::ui::UiDocument::errors`]), in the
    /// confirmation's `locale`: hosts show them, else their own line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl PaymentConfirmationError {
    pub(crate) fn rejected(code: Option<&str>, words: impl Fn(&str) -> Option<String>) -> Self {
        let code = code.filter(|code| !code.is_empty());
        Self {
            key: PLUGIN_REJECTED_KEY.to_owned(),
            code: code.map(str::to_owned),
            message: code.and_then(words),
        }
    }
}

/// A plugin's own refusal (`sdk.plugin.rejected`), not a platform or
/// transport failure.
pub(crate) fn is_rejection(error: &CoreSdkError) -> bool {
    matches!(error, CoreSdkError::Localized { reason, .. } if reason == PLUGIN_REJECTED_KEY)
}

/// One scoped credential exchange. Proof, ticket and the authorized provider
/// stay inside the exchange. A driver may repeat only an explicit refusal.
pub enum ConfirmationStep {
    Refused,
    Finished(Value),
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
pub trait ConfirmationExchange: Send {
    async fn attempt(&mut self, last: bool) -> Result<ConfirmationStep>;
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
pub trait ConfirmationDriver: Send + Sync {
    async fn confirm(&self, exchange: &mut dyn ConfirmationExchange) -> Result<Value>;
}

/// The end of a payment confirmation ([`PluginCapabilityHost::payment_settled`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentSettled {
    pub plugin_id: String,
    pub order_id: String,
}

/// One position fix, confirmed by the viewer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationPrompt {
    pub plugin_id: String,
    pub precision: UiLocationPrecision,
}

/// A file the host captured or picked.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CapturedFile {
    pub file_name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// A position fix, in degrees (WGS 84) and metres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocationFix {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy_m: Option<f64>,
}

/// What every host implements once, for every plugin.
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
pub trait PluginCapabilityHost: Send + Sync {
    /// Ask the viewer whether the plugin may use the capability: this once,
    /// always (kept), or not.
    async fn consent(&self, prompt: CapabilityConsentPrompt) -> ConsentDecision;
    async fn capture_document(
        &self,
        prompt: DocumentCapturePrompt,
    ) -> CapabilityHostAnswer<CapturedFile>;
    async fn pick_file(&self, prompt: FilePickPrompt) -> CapabilityHostAnswer<CapturedFile>;
    /// Scan a QR code through the host. Hosts without a scanner may leave it unavailable.
    async fn scan_code(&self, _plugin_id: &str) -> CapabilityHostAnswer<String> {
        CapabilityHostAnswer::Unavailable
    }
    /// `Done` carries the proof (a JSON object, at most 4 KiB) the payment
    /// provider checks.
    async fn confirm_payment(
        &self,
        prompt: PaymentConfirmationPrompt,
    ) -> CapabilityHostAnswer<Map<String, Value>>;
    async fn locate_once(&self, prompt: LocationPrompt) -> CapabilityHostAnswer<LocationFix>;
    /// The engine is done with the confirmation of this order: paid, or
    /// failed for good (the caller of `plugin_capability_invoke` gets which).
    /// A host that kept its panel busy after answering closes it. Sent once
    /// per confirmation, also after a cancel; nothing to answer.
    async fn payment_settled(&self, _settled: PaymentSettled) {}
}
