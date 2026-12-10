//! 插件用宿主能力时宿主要做的那一份：征得同意、拍证件、选文件、扫码、定位。
//! 每个宿主实现一次 [`PluginCapabilityHost`]，对所有插件都一样。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use flare_im_plugin_sdk_protocol::ui::{
    ClientPlugin, NativeCapability, NativeParams, UiDocumentSide, UiLocationPrecision,
    UiLocationValue,
};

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
    async fn locate_once(&self, prompt: LocationPrompt) -> CapabilityHostAnswer<LocationFix>;
}

/// Link QR codes go through the app's trusted scan router. This bridge returns
/// a bounded text code, without making the host navigate or exposing a URL token.
pub(crate) fn valid_plugin_qr_text(text: &str) -> bool {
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
