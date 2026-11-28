//! Session storage is supplied by the host, either already opened or through an account-scoped factory.

pub use crate::infrastructure::platform::files::paths::{
    default_sdk_data_root, dev_data_dir_relative_to_cwd, parse_data_url_to_path,
    resolve_sdk_data_root, sanitize_user_id_for_dir,
};

use crate::domain::config::{CoreEndpoints, SdkAppConfig, SdkResourceProfile};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::platform::storage::secure_keys::SecureKeyStore;
use crate::runtime::assembler::device_config::SdkConfig;
use std::sync::Arc;

/// 上层可选覆盖项（JSON 字段为 SDK canonical camelCase）。
///
/// 宿主使用 `endpoints` 提供 Core HTTP 和 WebSocket 地址，QUIC 与媒体地址可选。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SdkConfigOverlay {
    pub data_url: Option<String>,
    pub endpoints: Option<CoreEndpoints>,
    /// 宿主应用信息：版本、构建号、分发渠道、更新通道。给了就整体替换构建期的值。
    pub app: Option<SdkAppConfig>,
    pub tenant_id: Option<String>,
    /// Stable client device id for multi-device delivery and sync cursors.
    pub device_id: Option<String>,
    /// 单次握手（含 CONNECT_ACK）时限的本机覆盖（秒），默认 8 秒。
    pub connect_timeout_secs: Option<u64>,
    /// 运行资源预算 profile（`desktop` / `mobile`）。
    pub resource_profile: Option<SdkResourceProfile>,
    pub sync_batch_size: Option<u32>,
    /// Init/重连后会话消息补拉并发数（默认 4）。
    pub init_message_sync_concurrency: Option<u32>,
    pub event_bus_capacity: Option<usize>,
    pub event_dedupe_capacity: Option<usize>,
    pub message_dedupe_capacity: Option<usize>,
    pub ack_timeout_secs: Option<u64>,
    pub ack_max_retries: Option<u32>,
    pub ack_max_in_flight: Option<usize>,
    /// 私有部署的信任根（全局）。证书钉扎按接入点来自接入清单，没有全局配置项。
    pub tls_ca_cert_path: Option<String>,
    /// 内联信任 CA（PEM 或 base64 DER），见 [`crate::runtime::assembler::device_config::SdkConfig::tls_ca_cert`]。
    pub tls_ca_cert: Option<String>,
    pub enable_metrics: Option<bool>,
    /// 接入 token 来源（见 [`SdkAuthConfig`]）。
    pub auth: Option<crate::domain::config::SdkAuthConfig>,
}

/// 将上层 overlay 合并进默认 [`SdkConfig`]。仅覆盖 `Some(...)` 字段。
pub fn merge_sdk_config(overlay: Option<&SdkConfigOverlay>) -> SdkConfig {
    merge_sdk_config_onto(SdkConfig::default(), overlay)
}

/// 把 overlay 叠到**已有的**配置上（登录重建会话时用构建期配置作底）。
///
/// 只拿默认值作底的后果实测过：宿主在构建期配好的项在登录那一刻被默认值顶掉。
pub fn merge_sdk_config_onto(
    mut config: SdkConfig,
    overlay: Option<&SdkConfigOverlay>,
) -> SdkConfig {
    let Some(o) = overlay else {
        return config;
    };
    if o.endpoints.is_some() {
        config.endpoints = o.endpoints.clone();
    }
    if let Some(app) = &o.app {
        config.app = app.clone();
    }
    if o.tenant_id.is_some() {
        config.tenant_id = o.tenant_id.clone();
    }
    if o.device_id.is_some() {
        config.device_id = o.device_id.clone();
    }
    if o.connect_timeout_secs.is_some() {
        config.connect_timeout_secs = o.connect_timeout_secs;
    }
    if let Some(profile) = o.resource_profile {
        config.resource_profile = profile;
    }
    if o.sync_batch_size.is_some() {
        config.sync_batch_size = o.sync_batch_size;
    }
    if o.init_message_sync_concurrency.is_some() {
        config.init_message_sync_concurrency = o.init_message_sync_concurrency;
    }
    if o.event_bus_capacity.is_some() {
        config.event_bus_capacity = o.event_bus_capacity;
    }
    if o.event_dedupe_capacity.is_some() {
        config.event_dedupe_capacity = o.event_dedupe_capacity;
    }
    if o.message_dedupe_capacity.is_some() {
        config.message_dedupe_capacity = o.message_dedupe_capacity;
    }
    if o.ack_timeout_secs.is_some() {
        config.ack_timeout_secs = o.ack_timeout_secs;
    }
    if o.auth.is_some() {
        config.auth = o.auth.clone();
    }
    if o.ack_max_retries.is_some() {
        config.ack_max_retries = o.ack_max_retries;
    }
    if o.ack_max_in_flight.is_some() {
        config.ack_max_in_flight = o.ack_max_in_flight;
    }
    if o.tls_ca_cert_path.is_some() {
        config.tls_ca_cert_path = o.tls_ca_cert_path.clone();
    }
    if o.tls_ca_cert.is_some() {
        config.tls_ca_cert = o.tls_ca_cert.clone();
    }
    if let Some(b) = o.enable_metrics {
        config.enable_metrics = b;
    }
    config
}

/// 解析连接 token。
///
/// 只认显式参数 `explicit_token`；引擎不从进程环境隐式取 token（移动端、wasm 没有可靠的环境，
/// 宿主要么显式传入，要么配 `sdk_config.auth` 由 SDK 向 Core API 签发）。
pub fn resolve_connect_token(user_id: &str, explicit_token: Option<&str>) -> Result<String> {
    if let Some(token) = explicit_token {
        let t = token.trim();
        if !t.is_empty() {
            return Ok(t.to_string());
        }
    }
    let _ = user_id;
    // 不再有本地签发回退：token 要么显式传入，要么配 `auth` 由 SDK 向 Core API 签发，要么应用自己拿。
    // 客户端本地签发意味着签名密钥进客户端。
    Err(CoreSdkError::localized(
        ErrorCode::ConfigurationError,
        "connect token required: pass an explicit token, or set sdk_config.auth so the SDK issues one from the Core API",
    ))
}

/// A composition root opens its backend for the account selected by prepare.
#[async_trait::async_trait]
pub trait AccountStoreOpener: std::any::Any + Send + Sync {
    async fn open(
        &self,
        data_root: &std::path::Path,
        tenant: &str,
        user: &str,
    ) -> Result<crate::storage::StoreProvider>;

    /// Optional host credential vault and its namespace/tenant, shared across reconnects.
    fn credential_store(&self, _tenant: &str) -> Option<(Arc<dyn SecureKeyStore>, String, String)> {
        None
    }
}

pub enum LoginDbKind {
    Open(Arc<dyn AccountStoreOpener>),
    Provided(Box<crate::storage::StoreProvider>),
}

impl LoginDbKind {
    /// Use an already opened provider for this login.
    pub fn provided(stores: crate::storage::StoreProvider) -> Self {
        Self::Provided(Box::new(stores))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/assembler/account_config/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/assembler/account_config/auth_overlay_tests.rs"]
mod auth_overlay_tests;
