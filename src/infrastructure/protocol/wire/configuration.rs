//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::config::model::endpoints::{CoreEndpoints, EndpointUpdate};
use crate::domain::config::model::platform::{
    PlatformKind, StorageConfig, StorageEncryptionConfig, StorageKind,
};
use crate::domain::config::model::sdk_config::SdkConfigFor;
use crate::domain::config::model::sdk_config::{SdkAppConfig, SdkAuthConfig, SdkResourceProfile};
use crate::domain::config::model::service_route::{RouteCredential, ServiceRoute};
use crate::domain::config::port::DeviceIdentity;
use std::collections::BTreeMap;

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(
    remote = "CoreEndpoints",
    rename_all = "camelCase",
    deny_unknown_fields
)]
#[schemars(rename = "CoreEndpoints")]
struct CoreEndpointsWire {
    /// Core API base URL, including any deployment path prefix.
    pub base_url: String,
    /// Fully qualified WebSocket gateway URL.
    pub websocket_url: String,
    /// Optional native QUIC gateway; WebSocket remains available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quic_url: Option<String>,
    /// Optional media API base. Defaults to the Core API base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_base_url: Option<String>,
    /// HTTP base per service namespace (route id). The namespace names a route only;
    /// its credential policy comes from the route registered for it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub service_base_urls: BTreeMap<String, String>,
}

/// Result of accepting a new set of addresses. Link readiness is reported
/// separately through normal connection status.
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(remote = "EndpointUpdate", rename_all = "camelCase")]
#[schemars(rename = "EndpointUpdate")]
struct EndpointUpdateWire {
    /// Accepted endpoint generation for this initialized client.
    pub revision: u32,
    pub changed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "PlatformKind", rename_all = "snake_case")]
enum PlatformKindWire {
    Web,
    Android,
    Ios,
    HarmonyArkTs,
    HarmonyCangjie,
    ReactNative,
    UniApp,
    Electron,
    Tauri,
    Flutter,
    Native,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "StorageKind", rename_all = "snake_case")]
enum StorageKindWire {
    Memory,
    Sqlite,
    IndexedDb,
    Custom,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "StorageConfig")]
struct StorageConfigWire {
    pub kind: StorageKind,
    pub namespace: String,
    pub app_id: String,
    pub user_id: String,
    pub path: Option<String>,
    #[serde(default)]
    pub encryption: StorageEncryptionConfig,
}

/// The credential a route attaches to its requests.
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(remote = "RouteCredential", rename_all = "camelCase")]
#[schemars(rename = "RouteCredential")]
enum RouteCredentialWire {
    /// The session bearer installed for this namespace; only sent to trusted origins.
    Session,
    /// An audience-bound short-lived token from the route's token provider.
    Delegated,
    /// A token the host's token provider supplies.
    Host,
    /// No SDK credential or identity header.
    None,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(remote = "ServiceRoute", rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ServiceRoute")]
struct ServiceRouteWire {
    /// Base URL. Absent: the namespace's address in `endpoints.serviceBaseUrls`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default)]
    pub credential: RouteCredential,
    /// Required for `session`: the host explicitly trusts this route's origin with the session bearer.
    #[serde(default)]
    pub trust_session: bool,
    /// SPKI SHA-256 pins, in the form endpoint pins use, checked on top of the trust roots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// Default request headers; caller headers override them except injected credentials.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Lets full URLs and redirects reach loopback / private / link-local hosts through this route.
    #[serde(default)]
    pub allow_private_network: bool,
}

/// Runtime resource budget selected by the host app.
///
/// The profile only supplies defaults. Explicit numeric config fields still win,
/// so production apps can tune one knob without forking the whole profile.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "SdkResourceProfile", rename_all = "snake_case")]
#[schemars(rename = "SdkResourceProfile")]
enum SdkResourceProfileWire {
    /// Balanced defaults for desktop and server-like hosts.
    Desktop,
    /// Conservative defaults for mobile devices and memory-constrained hosts.
    Mobile,
}

/// 宿主应用信息（`app`）：CONNECT 时上报，更新中心按它判断渠道与版本。
///
/// 只用宿主（或平台包代采）给的真实值；没给的字段不上报，服务端看到缺省即知「未知」，
/// 不能用一个假值冒充。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "SdkAppConfig", rename_all = "camelCase")]
#[schemars(rename = "SdkAppConfig")]
struct SdkAppConfigWire {
    /// 版本名（如 `3.2.1`），CONNECT 时作为 `app_version` 上报，只用于展示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 构建号：单调递增的整数，服务端做版本比较（强制升级、灰度）只看它。CONNECT 时以十进制字符串
    /// 放进 `app_build`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<u64>,
    /// 分发渠道：`appstore`、`play`、`appgallery`、`direct`、`web`、`tauri` 等，CONNECT 时作为
    /// `distribution` 上报。浏览器（wasm）未配置时取 `web`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distribution: Option<String>,
    /// 更新通道（如 `stable`、`beta`）：更新中心按它挑发布清单，不上报到 CONNECT。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Web 运行中的构建标识（如 `20261105-abc`）：Web 的 `build` 不单调可比，是否更新看它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    /// 桌面目标（如 `darwin-aarch64`）：发布清单按它挑桌面制品。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 界面语言（BCP-47，如 `zh-Hant-TW`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
}

/// Optional SDK-managed connect token issuance and renewal through the configured Core API.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "SdkAuthConfig", rename_all = "camelCase")]
#[schemars(rename = "SdkAuthConfig")]
struct SdkAuthConfigWire {
    /// 签发接口在 Core API 上的路径（以 `/` 开头的相对路径）；不给用 [`Self::DEFAULT_TOKEN_PATH`]。
    /// 相对于 `endpoints.baseUrl`，必须以 `/` 开头。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_endpoint: Option<String>,
    /// 到期前多少秒刷新，默认 300。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_lead_secs: Option<u64>,
}

model_wire!(CoreEndpoints, CoreEndpointsWire);
model_wire!(EndpointUpdate, EndpointUpdateWire);
model_json!(PlatformKind, PlatformKindWire);
model_json!(StorageKind, StorageKindWire);
model_json!(StorageConfig, StorageConfigWire);
model_wire!(RouteCredential, RouteCredentialWire);
model_wire!(ServiceRoute, ServiceRouteWire);
model_wire!(SdkResourceProfile, SdkResourceProfileWire);
model_wire!(SdkAppConfig, SdkAppConfigWire);
model_wire!(SdkAuthConfig, SdkAuthConfigWire);

fn is_default_app_config(app: &SdkAppConfig) -> bool {
    *app == SdkAppConfig::default()
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "SdkConfigFor", bound(serialize = "", deserialize = ""))]
struct SdkConfigWire<D: DeviceIdentity<ConfiguredId = String>> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoints: Option<CoreEndpoints>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "endpointDevelopmentMode"
    )]
    pub endpoint_development_mode: Option<bool>,
    /// 宿主应用信息（版本、构建号、分发渠道、更新通道）。
    #[serde(default, skip_serializing_if = "is_default_app_config")]
    pub app: SdkAppConfig,
    pub app_id: Option<String>,
    /// Stable client device id used by connection metadata and sync cursors.
    ///
    /// Only the host's own value: `None` (the default) means the host named no
    /// device, and [`Self::effective_device_id`] then reports the one id of
    /// the current process or web page. Push and token binding need the host's
    /// persisted value and read this field, so a default never stands in for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<D::ConfiguredId>,
    /// 单次握手（传输 + TLS + CONNECT_ACK）时限的本机覆盖（秒）。不设时用清单
    /// 默认 8 秒；只在联调慢网络或测试时设置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_secs: Option<u64>,
    #[serde(default)]
    pub resource_profile: SdkResourceProfile,
    pub sync_batch_size: Option<u32>,
    pub init_message_sync_concurrency: Option<u32>,
    pub event_bus_capacity: Option<usize>,
    pub event_dedupe_capacity: Option<usize>,
    pub message_dedupe_capacity: Option<usize>,
    pub ack_timeout_secs: Option<u64>,
    pub ack_max_retries: Option<u32>,
    pub ack_max_in_flight: Option<usize>,
    /// 私有部署的信任根（全局）：自建 CA 的证书路径。证书钉扎不在这里，按接入点来自接入清单
    /// （`spkiPins`），建连、REST 请求与探活时只对选中的那个接入点生效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_ca_cert_path: Option<String>,
    /// 内联的信任 CA 证书（PEM 文本或 base64 DER）。移动端没有可靠的文件路径可给 `tls_ca_cert_path`，
    /// 用它把自建 CA 直接塞进配置；与 `tls_ca_cert_path` 同时给时以本项为准。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_ca_cert: Option<String>,
    pub enable_metrics: bool,
    /// SDK 托管连接令牌；`None` 表示令牌由宿主给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<SdkAuthConfig>,
}

impl<D: DeviceIdentity<ConfiguredId = String>> Serialize for SdkConfigFor<D> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SdkConfigWire::serialize(self, serializer)
    }
}

impl<'de, D: DeviceIdentity<ConfiguredId = String>> Deserialize<'de> for SdkConfigFor<D> {
    fn deserialize<De: serde::Deserializer<'de>>(deserializer: De) -> Result<Self, De::Error> {
        SdkConfigWire::deserialize(deserializer)
    }
}
