use super::credential_scope::HttpCredentialLease;
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[cfg(target_arch = "wasm32")]
use super::http_client_wasm as wasm_http;
#[cfg(not(target_arch = "wasm32"))]
use super::http_error_from_response_status;
#[cfg(not(target_arch = "wasm32"))]
use crate::error::ErrorCode;
use crate::error::{CoreSdkError, Result};
use base64::Engine as _;
#[cfg(not(target_arch = "wasm32"))]
use flare_im_transport::TlsConfig as CoreTlsConfig;
#[cfg(not(target_arch = "wasm32"))]
use flare_im_transport::cert::create_client_config_with_tls;
use tokio::sync::RwLock;
use uuid::Uuid;

/// 直传上传的进度回调：参数是已经交给网络层的累计字节数。
///
/// 单次 PUT 以前只能报「开始」和「完成」两个点，大文件上传期间进度条一直停在 0。
pub use crate::domain::config::port::SentBytesCallback;

/// 原生端流式上传的分块大小：进度粒度，也是每次交给 hyper 的最大块。
#[cfg(not(target_arch = "wasm32"))]
const UPLOAD_PROGRESS_CHUNK: usize = 64 * 1024;

/// 把内存里的字节按块交给 hyper，每取走一块就报一次「此前的块已交出」。
///
/// 报的是块的起点而不是终点：取走一块只说明它进了发送缓冲，还没写出去。
/// 全部发完由调用方在响应成功后补报总字节数。
#[cfg(not(target_arch = "wasm32"))]
fn counted_bytes_body(data: bytes::Bytes, on_sent: SentBytesCallback) -> reqwest::Body {
    let total = data.len();
    let chunks = (0..total).step_by(UPLOAD_PROGRESS_CHUNK).map(move |start| {
        on_sent(start as u64);
        let end = (start + UPLOAD_PROGRESS_CHUNK).min(total);
        Ok::<_, std::io::Error>(data.slice(start..end))
    });
    reqwest::Body::wrap_stream(futures_util::stream::iter(chunks))
}

#[cfg(not(target_arch = "wasm32"))]
fn counted_file_body(file: tokio::fs::File, on_sent: SentBytesCallback) -> reqwest::Body {
    use futures_util::StreamExt as _;
    let mut sent = 0u64;
    let stream = tokio_util::io::ReaderStream::with_capacity(file, UPLOAD_PROGRESS_CHUNK).map(
        move |chunk| {
            if let Ok(bytes) = &chunk {
                on_sent(sent);
                sent += bytes.len() as u64;
            }
            chunk
        },
    );
    reqwest::Body::wrap_stream(stream)
}

/// 从 Bearer JWT payload 提取 `sub`（不校验签名，仅用于补齐 `x-user-id` header）。
fn jwt_sub_unverified(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?.trim();
    if payload.is_empty() {
        return None;
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get("sub")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Renews the Core bearer after Core rejected it as expired.
///
/// The long connection authenticates once at CONNECT, so an expired bearer only
/// surfaces on Core HTTP (capabilities, plugins, media). The host owns refresh
/// single-flight and replay protection; the core asks at most once per rejected bearer.
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
pub trait CoreBearerRenewal: Send + Sync {
    /// The current Core bearer (a fresh one after a successful refresh), or `None`.
    async fn renew(&self) -> Option<String>;
}

#[derive(Clone, Default)]
struct CoreAuthState {
    token: String,
    epoch: u64,
    user: String,
    tenant: String,
    renewal: Option<Arc<dyn CoreBearerRenewal>>,
}

#[derive(Default)]
pub struct HttpRequestContext {
    /// Token, owner boundary and renewal authority are installed atomically.
    core_auth: RwLock<CoreAuthState>,
    /// Bearers of route scopes an extension owns (scope name → bearer), kept apart from
    /// the Core bearer so that installing one never overwrites the other.
    scoped_bearers: RwLock<HashMap<String, String>>,
    tenant_id: RwLock<String>,
    user_id: RwLock<String>,
    session_id: RwLock<String>,
    trace_id: Arc<RwLock<String>>,
    language: Arc<RwLock<String>>,
    /// Concurrent expiries renew once; later waiters reuse the bearer already renewed.
    core_renewal_gate: tokio::sync::Mutex<()>,
}

impl HttpRequestContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// A separate credential/principal lifecycle, sharing only non-secret metadata.
    pub fn fork_auth_scope(&self) -> Self {
        Self {
            trace_id: self.trace_id.clone(),
            language: self.language.clone(),
            ..Self::default()
        }
    }

    pub async fn set_core_bearer_renewal(&self, renewal: Option<Arc<dyn CoreBearerRenewal>>) {
        let mut core = self.core_auth.write().await;
        core.renewal = renewal;
        core.epoch = core.epoch.wrapping_add(1);
    }

    pub(crate) async fn core_epoch(&self) -> u64 {
        self.core_auth.read().await.epoch
    }

    pub(crate) async fn ensure_core_epoch(&self, expected: u64) -> Result<()> {
        if self.core_auth.read().await.epoch != expected {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::NotConnected,
                "Core request cancelled: credential owner changed",
            ));
        }
        Ok(())
    }

    /// The expected owner was captured before the original request, not after 401.
    async fn renew_core_bearer_for_epoch(&self, rejected: &str, expected: u64) -> Option<String> {
        let _gate = self.core_renewal_gate.lock().await;
        let renewal = {
            let core = self.core_auth.read().await;
            if core.epoch != expected || core.token.trim().is_empty() {
                return None;
            }
            if core.token != rejected {
                return Some(core.token.clone());
            }
            core.renewal.clone()?
        };
        let fresh = renewal
            .renew()
            .await
            .filter(|token| !token.trim().is_empty() && token != rejected)?;
        let mut core = self.core_auth.write().await;
        if core.epoch != expected || core.token.trim().is_empty() {
            return None;
        }
        if core.token != rejected {
            return Some(core.token.clone());
        }
        core.token = fresh.clone();
        Some(fresh)
    }

    pub async fn set_auth_context(&self, token: String, language: Option<String>) {
        {
            let mut core = self.core_auth.write().await;
            // Clear and the next authenticated installation are separate owner
            // boundaries. A request born without credentials cannot later borrow them.
            if token.trim().is_empty() || core.token.trim().is_empty() {
                core.epoch = core.epoch.wrapping_add(1);
            }
            if token.trim().is_empty() {
                core.user.clear();
                core.tenant.clear();
            }
            core.token = token;
        }
        if let Some(language) = language {
            *self.language.write().await = language;
        }
    }

    /// Install the bearer of credential `scope` with the request identity
    /// (`x-tenant-id` / `x-user-id` / `x-trace-id`). Clients bound to the scope
    /// ([`HttpClient::with_credential_scope`]) send it; Core HTTP never does.
    pub async fn set_scoped_context(
        &self,
        scope: &str,
        bearer: String,
        tenant_id: String,
        user_id: String,
        language: Option<String>,
    ) {
        self.scoped_bearers
            .write()
            .await
            .insert(scope.to_string(), bearer);
        *self.tenant_id.write().await = tenant_id;
        *self.user_id.write().await = user_id;
        if self.trace_id.read().await.is_empty() {
            *self.trace_id.write().await = Uuid::new_v4().to_string();
        }
        if let Some(language) = language {
            *self.language.write().await = language;
        }
    }

    /// Drop every scoped bearer and the request identity and session installed with them.
    pub async fn clear_scoped_context(&self) {
        self.scoped_bearers.write().await.clear();
        *self.tenant_id.write().await = String::new();
        *self.user_id.write().await = String::new();
        *self.session_id.write().await = String::new();
    }

    /// The session represented by the scoped bearers, sent as `x-session-id` so the
    /// backend can tell this session from the account's other active sessions.
    pub async fn set_session_id(&self, session_id: String) {
        *self.session_id.write().await = session_id.trim().to_string();
    }

    /// 补齐或刷新 `x-user-id` / `x-tenant-id`（IM `login` 后扩展的后台请求依赖此字段）。
    pub async fn ensure_identity(&self, user_id: &str, tenant_id: &str) {
        let uid = user_id.trim();
        let tid = if tenant_id.trim().is_empty() {
            String::new()
        } else {
            crate::domain::config::model::defaults::normalize_tenant_id(tenant_id.trim())
        };
        {
            let mut core = self.core_auth.write().await;
            if (!uid.is_empty() && core.user != uid) || (!tid.is_empty() && core.tenant != tid) {
                core.epoch = core.epoch.wrapping_add(1);
                if !uid.is_empty() {
                    core.user = uid.to_string();
                }
                if !tid.is_empty() {
                    core.tenant = tid.clone();
                }
            }
        }
        // Explicitly installed scoped contexts keep their own identity.
        if !uid.is_empty() {
            *self.user_id.write().await = uid.to_string();
        }
        if !tid.is_empty() {
            *self.tenant_id.write().await = tid;
        }
    }

    /// 从 `scope` 的 Bearer（为空时用 IM Bearer）解析 `sub` 并写回 `user_id`（JWT 形态：`a.b.c`）。
    pub async fn sync_user_id_from_token(&self, scope: Option<&str>) {
        let scoped = self.scoped_bearer(scope).await;
        let token = if !scoped.trim().is_empty() {
            scoped
        } else {
            self.core_auth.read().await.token.clone()
        };
        if let Some(sub) = jwt_sub_unverified(token.trim()) {
            *self.user_id.write().await = sub;
        }
    }

    pub async fn set_trace_id(&self, trace_id: String) {
        *self.trace_id.write().await = trace_id;
    }

    async fn scoped_bearer(&self, scope: Option<&str>) -> String {
        match scope {
            Some(scope) => self
                .scoped_bearers
                .read()
                .await
                .get(scope)
                .cloned()
                .unwrap_or_default(),
            None => String::new(),
        }
    }

    /// Headers for Core HTTP (media, presence): the IM Bearer when set. Scoped
    /// bearers belong to extension backends and Core does not accept them.
    pub async fn build_core_headers(&self) -> HashMap<String, String> {
        self.core_headers_for_epoch(None).await.unwrap_or_default()
    }

    async fn core_headers_for_epoch(
        &self,
        expected: Option<u64>,
    ) -> Result<HashMap<String, String>> {
        let core = self.core_auth.read().await.clone();
        if expected.is_some_and(|epoch| epoch != core.epoch) {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::NotConnected,
                "Core request cancelled: credential owner changed",
            ));
        }
        let mut headers = self.metadata_headers().await;
        if !core.token.trim().is_empty() {
            headers.insert(
                "Authorization".into(),
                format!("Bearer {}", core.token.trim()),
            );
        }
        headers.insert(
            "x-tenant-id".into(),
            crate::domain::config::model::defaults::normalize_tenant_id(core.tenant),
        );
        if !core.user.is_empty() {
            headers.insert("x-user-id".into(), core.user);
        }
        self.ensure_core_epoch(core.epoch).await?;
        Ok(headers)
    }

    /// Headers for a request in credential `scope`: that scope's bearer when set,
    /// none without a scope. Identity and session headers are shared by all scopes.
    pub async fn build_scoped_headers(&self, scope: Option<&str>) -> HashMap<String, String> {
        let token = self.scoped_bearer(scope).await;
        let mut tenant_id = crate::domain::config::model::defaults::normalize_tenant_id(
            self.tenant_id.read().await.trim(),
        );
        let mut user_id = self.user_id.read().await.trim().to_string();
        if user_id.is_empty()
            && !token.trim().is_empty()
            && let Some(sub) = jwt_sub_unverified(token.trim())
        {
            user_id = sub.clone();
            *self.user_id.write().await = sub;
        }
        if tenant_id.is_empty() {
            tenant_id = "0".to_string();
        }
        *self.tenant_id.write().await = tenant_id.clone();
        let session_id = self.session_id.read().await.clone();
        let mut headers = self.metadata_headers().await;
        if !token.trim().is_empty() {
            headers.insert(
                "Authorization".to_string(),
                format!("Bearer {}", token.trim()),
            );
        }
        if !tenant_id.is_empty() {
            headers.insert("x-tenant-id".to_string(), tenant_id);
        }
        if !user_id.is_empty() {
            headers.insert("x-user-id".to_string(), user_id);
        }
        if !session_id.is_empty() {
            headers.insert("x-session-id".to_string(), session_id);
        }
        headers
    }

    async fn metadata_headers(&self) -> HashMap<String, String> {
        let trace_id = self.trace_id.read().await.clone();
        let language = self.language.read().await.clone();
        let mut headers = HashMap::new();
        if trace_id.is_empty() {
            headers.insert("x-trace-id".to_string(), Uuid::new_v4().to_string());
        } else {
            headers.insert("x-trace-id".to_string(), trace_id);
        }
        headers.insert("x-request-id".to_string(), Uuid::new_v4().to_string());
        if !language.trim().is_empty() {
            headers.insert("Accept-Language".to_string(), language);
        }
        headers
    }
}

/// Core rejected the bearer as expired (401 with the typed reason `TOKEN_EXPIRED`): the only rejection that
/// permits one renewal and retry. A revoked or otherwise refused bearer is final.
pub(crate) fn is_core_bearer_expired(error: &CoreSdkError) -> bool {
    error
        .as_localized()
        .and_then(|error| error.params)
        .is_some_and(|params| {
            params.get("httpStatus").map(String::as_str) == Some("401")
                && params.get("machineReason").map(String::as_str) == Some("TOKEN_EXPIRED")
        })
}

/// 请求发送失败时的错误。
///
/// 连接阶段就失败（DNS 解析、拒绝连接、网络不可达、TLS 握手）时请求根本没离开本机，
/// 标成 [`ErrorCode::NetworkUnreachable`]：调用方据此可以放心重发一次性的请求——典型是
/// 刷新令牌，服务端把同一枚刷新令牌的第二次使用当成泄露，会吊销该用户全部会话，所以
/// 「可能已送达」的失败绝不能重发，而「肯定没发出去」的必须能重发，否则合盖唤醒那一下
/// 网络还没起来，会话续期就被永久卡死。连接中途断开、超时等分不清服务端是否已处理，
/// 仍按系统错误。
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn send_failure(error: reqwest::Error) -> CoreSdkError {
    let reason = format!("http request failed: {error}");
    if error.is_connect() {
        CoreSdkError::localized(crate::error::ErrorCode::NetworkUnreachable, reason)
    } else {
        CoreSdkError::system(reason)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/http_client/tests.rs"]
mod tests;

#[derive(Clone)]
pub struct HttpClient {
    #[cfg(target_arch = "wasm32")]
    local_tasks: crate::domain::session::port::LocalTaskSpawner,
    base_url: String,
    context: Option<Arc<HttpRequestContext>>,
    credential_lease: Option<HttpCredentialLease>,
    /// 按服务路由：每次请求向选路器取接入点（REST 跟随 IM 当前接入点）并按 §3.9 重试。
    /// 没有时 `base_url` 是固定入口（显式端点：令牌签发、测试替身）。
    router: Option<super::router::HttpRouter>,
    /// Core HTTP client: send the IM Bearer rather than a scoped one.
    core_bearer: bool,
    /// The context credential scope whose bearer this non-Core client sends.
    credential_scope: Option<String>,
    retry_enabled: bool,
    #[cfg(not(target_arch = "wasm32"))]
    client: reqwest::Client,
    #[cfg(not(target_arch = "wasm32"))]
    tls_config_error: Option<String>,
    /// 信任根（系统根 + 配置的私有 CA）。接入点的 SPKI 钉扎在它上面按请求叠加。
    #[cfg(not(target_arch = "wasm32"))]
    tls: CoreTlsConfig,
    /// 路由客户端的 DNS 解析器（DNS 失败或结果可疑时按接入点的 `ipHints` 直连）。固定入口没有接入点，不用它。
    /// 按钉扎集合缓存的客户端（克隆共享）：同一接入点的请求复用连接池。
    #[cfg(not(target_arch = "wasm32"))]
    pinned_clients: Arc<std::sync::Mutex<HashMap<Vec<String>, PinnedClient>>>,
    /// Pools for private raw transfers. These fail closed when the strict
    /// no-redirect client cannot be built; ordinary API clients are unchanged.
    #[cfg(not(target_arch = "wasm32"))]
    private_clients: Arc<std::sync::Mutex<HashMap<Vec<String>, PinnedClient>>>,
}

/// 某组钉扎对应的客户端；钉扎本身无效时记下原因，绝不退回不校验钉扎的客户端。
#[cfg(not(target_arch = "wasm32"))]
type PinnedClient = std::result::Result<reqwest::Client, String>;

/// 缓存的钉扎客户端上限：钉扎集合与接入点一一对应，正常远小于它；超出（清单频繁轮换）就整体重建。
#[cfg(not(target_arch = "wasm32"))]
const MAX_PINNED_CLIENTS: usize = 32;

impl HttpClient {
    #[cfg(not(target_arch = "wasm32"))]
    fn build_reqwest_client(tls: Option<&CoreTlsConfig>) -> (reqwest::Client, Option<String>) {
        let (builder, tls_config_error) = Self::reqwest_builder(tls);
        let client = match builder.build() {
            Ok(client) => client,
            Err(err) => {
                tracing::warn!("build reqwest client with timeout failed: {err}");
                reqwest::Client::new()
            }
        };
        (client, tls_config_error)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn reqwest_builder(tls: Option<&CoreTlsConfig>) -> (reqwest::ClientBuilder, Option<String>) {
        // 时限与 wasm 端共用一份（`super::HTTP_REQUEST_TIMEOUT`），两端行为不再各自漂移。
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            // Auth and revoke-only capabilities are endpoint-bound. Core APIs
            // must return an explicit final response, never forward a write body.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(super::HTTP_CONNECT_TIMEOUT)
            .timeout(super::HTTP_REQUEST_TIMEOUT);
        let mut tls_config_error = None;
        if let Some(tls) = tls
            && tls.requires_custom_client_tls()
        {
            match create_client_config_with_tls(tls) {
                Ok(config) => builder = builder.use_preconfigured_tls(config),
                Err(err) => {
                    let message = format!("build reqwest pinned TLS config failed: {err}");
                    tracing::warn!("{message}");
                    tls_config_error = Some(message);
                }
            }
        }
        (builder, tls_config_error)
    }

    pub fn new(base_url: impl Into<String>) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let (client, tls_config_error) = Self::build_reqwest_client(None);
        Self {
            base_url: base_url.into(),
            context: None,
            credential_lease: None,
            router: None,
            core_bearer: false,
            credential_scope: None,
            retry_enabled: true,
            #[cfg(target_arch = "wasm32")]
            local_tasks: flare_im_transport::client::runtime::spawn_client_task,
            #[cfg(not(target_arch = "wasm32"))]
            client,
            #[cfg(not(target_arch = "wasm32"))]
            tls_config_error,
            #[cfg(not(target_arch = "wasm32"))]
            tls: CoreTlsConfig::none(),
            #[cfg(not(target_arch = "wasm32"))]
            #[cfg(not(target_arch = "wasm32"))]
            pinned_clients: Arc::default(),
            #[cfg(not(target_arch = "wasm32"))]
            private_clients: Arc::default(),
        }
    }

    pub fn with_context(base_url: impl Into<String>, context: Arc<HttpRequestContext>) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let (client, tls_config_error) = Self::build_reqwest_client(None);
        Self {
            base_url: base_url.into(),
            context: Some(context),
            credential_lease: None,
            router: None,
            core_bearer: false,
            credential_scope: None,
            retry_enabled: true,
            #[cfg(target_arch = "wasm32")]
            local_tasks: flare_im_transport::client::runtime::spawn_client_task,
            #[cfg(not(target_arch = "wasm32"))]
            client,
            #[cfg(not(target_arch = "wasm32"))]
            tls_config_error,
            #[cfg(not(target_arch = "wasm32"))]
            tls: CoreTlsConfig::none(),
            #[cfg(not(target_arch = "wasm32"))]
            #[cfg(not(target_arch = "wasm32"))]
            pinned_clients: Arc::default(),
            #[cfg(not(target_arch = "wasm32"))]
            private_clients: Arc::default(),
        }
    }

    /// A client without request context (no bearer token or refresh), such as
    /// login and token refresh, that verifies the server with `tls`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_tls(base_url: impl Into<String>, tls: CoreTlsConfig) -> Self {
        let (client, tls_config_error) = Self::build_reqwest_client(Some(&tls));
        Self {
            base_url: base_url.into(),
            context: None,
            credential_lease: None,
            router: None,
            core_bearer: false,
            credential_scope: None,
            retry_enabled: true,
            #[cfg(target_arch = "wasm32")]
            local_tasks: flare_im_transport::client::runtime::spawn_client_task,
            client,
            tls_config_error,
            tls,
            pinned_clients: Arc::default(),
            private_clients: Arc::default(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_context_and_tls(
        base_url: impl Into<String>,
        context: Arc<HttpRequestContext>,
        tls: CoreTlsConfig,
    ) -> Self {
        let (client, tls_config_error) = Self::build_reqwest_client(Some(&tls));
        Self {
            base_url: base_url.into(),
            context: Some(context),
            credential_lease: None,
            router: None,
            core_bearer: false,
            credential_scope: None,
            retry_enabled: true,
            #[cfg(target_arch = "wasm32")]
            local_tasks: flare_im_transport::client::runtime::spawn_client_task,
            client,
            tls_config_error,
            tls,
            pinned_clients: Arc::default(),
            private_clients: Arc::default(),
        }
    }

    /// A Core HTTP client that reads the current endpoints before each request.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn routed(
        router: super::router::HttpRouter,
        context: Arc<HttpRequestContext>,
        tls: CoreTlsConfig,
    ) -> Self {
        let (client, tls_config_error) = Self::build_reqwest_client(Some(&tls));
        Self {
            base_url: String::new(),
            context: Some(context),
            credential_lease: None,
            router: Some(router),
            core_bearer: false,
            credential_scope: None,
            retry_enabled: true,
            #[cfg(target_arch = "wasm32")]
            local_tasks: flare_im_transport::client::runtime::spawn_client_task,
            client,
            tls_config_error,
            tls,
            pinned_clients: Arc::default(),
            private_clients: Arc::default(),
        }
    }

    /// 按服务路由的客户端（浏览器）。TLS 与证书校验由浏览器负责，接入点的钉扎在这里不生效。
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn routed(
        router: super::router::HttpRouter,
        context: Arc<HttpRequestContext>,
    ) -> Self {
        let mut client = Self::with_context(String::new(), context);
        client.router = Some(router);
        client
    }

    pub(crate) fn for_media(&self) -> Self {
        let mut client = self.anonymous_clone();
        client.router = self
            .router
            .as_ref()
            .map(|router| router.for_service(super::router::CoreHttpService::Media));
        client
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn with_local_tasks(
        mut self,
        spawn: crate::domain::session::port::LocalTaskSpawner,
    ) -> Self {
        self.local_tasks = spawn;
        self
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn local_tasks(&self) -> crate::domain::session::port::LocalTaskSpawner {
        self.local_tasks
    }

    pub fn is_routed(&self) -> bool {
        self.router.is_some()
    }

    /// 稳定的部署标识：固定入口为 base URL；路由客户端不随接入点切换变化。
    pub fn endpoint_identity(&self) -> String {
        match &self.router {
            Some(router) => router.deployment_identity(),
            None => self.base_url.clone(),
        }
    }

    /// 带幂等键的 POST：重试（换接入点、结果未知后再发）都复用同一个键，服务端按键返回首次结果。
    /// 键由调用方为「一次用户操作」生成一次（见 [`super::new_idempotency_key`]）。
    pub async fn post_idempotent<B, T>(
        &self,
        path: &str,
        body: &B,
        idempotency_key: &str,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let headers = HashMap::from([(
            super::IDEMPOTENCY_KEY_HEADER.to_owned(),
            idempotency_key.to_owned(),
        )]);
        self.post_with_headers(path, body, &headers).await
    }

    /// Authenticate with the IM token: for Core HTTP endpoints sharing a request
    /// context with a scoped extension client.
    pub fn with_core_bearer(mut self) -> Self {
        self.core_bearer = true;
        self.credential_lease = None;
        self
    }

    /// Bind an explicitly owned credential session to this request client.
    pub fn with_credential_lease(mut self, lease: HttpCredentialLease) -> Self {
        self.credential_lease = Some(lease);
        self.core_bearer = false;
        self
    }

    /// Rebind routing without inheriting the transport's authentication lifecycle.
    pub fn with_request_context(mut self, context: Arc<HttpRequestContext>) -> Self {
        self.context = Some(context);
        self.credential_lease = None;
        self.core_bearer = false;
        self.credential_scope = None;
        self
    }

    /// Send the context bearer of credential `scope` (installed with
    /// [`HttpRequestContext::set_scoped_context`]) instead of none.
    pub fn with_credential_scope(mut self, scope: impl Into<String>) -> Self {
        self.credential_scope = Some(scope.into());
        self.core_bearer = false;
        self
    }

    /// Clone the same authenticated route for a one-use input. A failure is final:
    /// neither access-point retries nor automatic bearer renewal resend its body.
    pub fn without_retries(&self) -> Self {
        let mut client = self.clone();
        client.retry_enabled = false;
        client
    }

    /// A lifecycle operation must never borrow the next account's mutable bearer.
    pub(crate) async fn pinned_core_auth(&self, token: String, user: &str, app: &str) -> Self {
        let mut client = self.clone();
        let context = Arc::new(HttpRequestContext::new());
        context.set_auth_context(token, None).await;
        context.ensure_identity(user, app).await;
        client.context = Some(context);
        client.core_bearer = true;
        client.credential_lease = None;
        client.credential_scope = None;
        client
    }
    pub(crate) fn anonymous_clone(&self) -> Self {
        let mut client = self.clone();
        client.context = None;
        client.credential_lease = None;
        client.core_bearer = false;
        client.credential_scope = None;
        client
    }

    /// 同一路由、不带请求上下文（不发鉴权与身份头）的客户端：登录前的认证接口用。
    pub fn without_request_context(&self) -> Self {
        self.anonymous_clone()
    }

    /// 服务内路径在当前入口上的完整 URL：路由客户端按选路取接入点，固定入口直接拼接。
    /// 服务端返回的相对地址（如静态图）要交给宿主直接加载时用。
    pub async fn url_for(&self, path: &str) -> Result<String> {
        Ok(self
            .resolve(&RequestTarget::path(path), &[], None)
            .await?
            .url)
    }

    async fn headers_from(&self, context: &HttpRequestContext) -> HashMap<String, String> {
        if self.core_bearer {
            context.build_core_headers().await
        } else {
            context
                .build_scoped_headers(self.credential_scope.as_deref())
                .await
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub(super) fn request_context(&self) -> Option<Arc<HttpRequestContext>> {
        self.context.clone()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn ensure_tls_ready(&self) -> Result<()> {
        if let Some(error) = &self.tls_config_error {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::ConfigurationError,
                error.clone(),
            ));
        }
        Ok(())
    }

    /// 带这组 SPKI 钉扎的客户端；没有钉扎时就是只做 CA 校验的基础客户端。钉扎无效时返回错误，
    /// 绝不退回不校验钉扎的客户端。
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn client_for(&self, spki_pins: &[String]) -> Result<reqwest::Client> {
        if spki_pins.is_empty() {
            return Ok(self.client.clone());
        }
        let mut key = spki_pins.to_vec();
        key.sort();
        let mut cache = self
            .pinned_clients
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !cache.contains_key(&key) {
            if cache.len() >= MAX_PINNED_CLIENTS {
                cache.clear();
            }
            let tls = self.tls.clone().with_spki_sha256_pins(key.clone());
            let built = match Self::build_reqwest_client(Some(&tls)) {
                (_, Some(error)) => Err(error),
                (client, None) => Ok(client),
            };
            cache.insert(key.clone(), built);
        }
        match &cache[&key] {
            Ok(client) => Ok(client.clone()),
            Err(error) => Err(CoreSdkError::localized(
                crate::error::ErrorCode::ConfigurationError,
                error.clone(),
            )),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn client_for_url(&self, _url: &str) -> Result<reqwest::Client> {
        self.client_for(&[])
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn private_client_for_url(&self, _url: &str) -> Result<reqwest::Client> {
        self.ensure_tls_ready()?;
        let pins = Vec::new();
        let mut cache = self
            .private_clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !cache.contains_key(&pins) && cache.len() >= MAX_PINNED_CLIENTS {
            cache.clear();
        }
        cache
            .entry(pins)
            .or_insert_with_key(|pins| {
                let tls = self.tls.clone().with_spki_sha256_pins(pins.clone());
                let (builder, tls_error) = Self::reqwest_builder(Some(&tls));
                if tls_error.is_some() {
                    Err("private HTTP TLS configuration unavailable".to_owned())
                } else {
                    builder
                        .redirect(reqwest::redirect::Policy::none())
                        .referer(false)
                        .build()
                        .map_err(|_| "private HTTP client unavailable".to_owned())
                }
            })
            .clone()
            .map_err(|_| {
                CoreSdkError::localized(
                    crate::error::ErrorCode::ConfigurationError,
                    "private HTTP transport unavailable",
                )
            })
    }

    /// Bounded raw PUT for object-bound private transfer URLs. Never forwards
    /// request identity, cookies or a redirect, and never logs the signed URL
    /// or response body. Uses the normal TLS roots/pins and request timeout.
    pub async fn put_private_bytes_full_url(
        &self,
        url: &str,
        data: &[u8],
        content_type: &str,
        max_bytes: usize,
    ) -> Result<()> {
        self.put_private_bytes_full_url_with_headers(
            url,
            data,
            content_type,
            &HashMap::new(),
            max_bytes,
        )
        .await
    }

    /// [`Self::put_private_bytes_full_url`] with caller-supplied, non-identity
    /// headers (e.g. the app build headers a gateway's version gate reads). They
    /// pass the same checks as a private read's headers: no session, cookie,
    /// tenant or forwarding header is accepted.
    pub async fn put_private_bytes_full_url_with_headers(
        &self,
        url: &str,
        data: &[u8],
        content_type: &str,
        explicit_headers: &HashMap<String, String>,
        max_bytes: usize,
    ) -> Result<()> {
        if !explicit_headers.is_empty() {
            super::private_download::validate(url, explicit_headers, max_bytes).map_err(|_| {
                CoreSdkError::localized(
                    crate::error::ErrorCode::InvalidParameter,
                    "invalid private upload input",
                )
            })?;
        }
        // 带 userinfo 的地址在解析时就被拒绝。
        let target = flare_access_contract::ParsedUrl::parse(url).map_err(|_| {
            CoreSdkError::localized(
                crate::error::ErrorCode::InvalidParameter,
                "invalid private upload URL",
            )
        })?;
        if !matches!(target.scheme(), "http" | "https")
            || target.fragment().is_some()
            || max_bytes == 0
            || data.len() > max_bytes
            || content_type.is_empty()
            || content_type.len() > 256
            || content_type.chars().any(char::is_control)
        {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::InvalidParameter,
                "invalid private upload input",
            ));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut request = self
                .private_client_for_url(url)?
                .put(url)
                .header(reqwest::header::CONTENT_TYPE, content_type);
            for (name, value) in explicit_headers {
                request = request.header(name.as_str(), value.as_str());
            }
            let response = request.body(data.to_vec()).send().await.map_err(|error| {
                CoreSdkError::localized(
                    if error.is_timeout() {
                        crate::error::ErrorCode::OperationTimeout
                    } else {
                        crate::error::ErrorCode::ServiceUnavailable
                    },
                    "private upload transport failed",
                )
            })?;
            if !response.status().is_success() {
                return Err(CoreSdkError::localized(
                    crate::error::ErrorCode::ServiceUnavailable,
                    "private upload rejected",
                ));
            }
            Ok(())
        }
        #[cfg(target_arch = "wasm32")]
        {
            wasm_http::put_private_bytes(
                self.local_tasks,
                url.to_owned(),
                data.to_vec(),
                content_type.to_owned(),
                explicit_headers.clone(),
            )
            .await
        }
    }

    /// An object-capability read with only caller-supplied, non-identity headers.
    /// Never merges the current session, follows a redirect, caches private bytes
    /// or includes a URL, credential, response header or body in diagnostics.
    /// `max_bytes` bounds the streamed body (up to 64 MiB); the whole transfer uses
    /// the normal request deadline. Only a final HTTP403 is PermissionDenied.
    pub async fn get_private_bytes_full_url(
        &self,
        url: &str,
        explicit_headers: &HashMap<String, String>,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, String)> {
        use super::private_download as private;
        private::validate(url, explicit_headers, max_bytes)?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut request = self
                .private_client_for_url(url)
                .map_err(|_| private::configuration())?
                .get(url)
                .header(reqwest::header::CACHE_CONTROL, "no-store")
                .header(reqwest::header::PRAGMA, "no-cache");
            for (key, value) in explicit_headers {
                request = request.header(key, value);
            }
            let mut response = request
                .send()
                .await
                .map_err(|error| private::transport(error.is_timeout()))?;
            if !response.status().is_success() {
                return Err(private::rejected(response.status().as_u16()));
            }
            if response
                .content_length()
                .is_some_and(|size| size > max_bytes as u64)
            {
                return Err(private::too_large());
            }
            let content_type = private::content_type(
                response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(private::response)?,
            )?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| private::transport(error.is_timeout()))?
            {
                private::append(&mut bytes, &chunk, max_bytes)?;
            }
            Ok((bytes, content_type))
        }
        #[cfg(target_arch = "wasm32")]
        {
            wasm_http::get_private_bytes(
                self.local_tasks,
                url.to_owned(),
                explicit_headers.clone(),
                max_bytes,
            )
            .await
        }
    }

    /// 发扩展后端请求前补齐身份（先写显式 user/tenant，再从本客户端凭据域的 JWT 回填）。
    pub async fn ensure_request_identity(&self, user_id: &str, tenant_id: &str) {
        if let Some(ctx) = &self.context {
            ctx.ensure_identity(user_id, tenant_id).await;
            ctx.sync_user_id_from_token(self.credential_scope.as_deref())
                .await;
        }
    }

    async fn context_headers(&self, core_epoch: Option<u64>) -> Result<HashMap<String, String>> {
        if let Some(lease) = &self.credential_lease {
            let credentials = lease.credentials().await?;
            let mut headers = match &self.context {
                Some(context) => context.metadata_headers().await,
                None => HashMap::new(),
            };
            headers.insert(
                "Authorization".into(),
                format!("Bearer {}", credentials.bearer),
            );
            headers.insert("x-user-id".into(), credentials.owner.user_id);
            headers.insert("x-tenant-id".into(), credentials.owner.tenant_id);
            if !credentials.session_id.is_empty() {
                headers.insert("x-session-id".into(), credentials.session_id);
            }
            lease.ensure_current().await?;
            Ok(headers)
        } else if let Some(ctx) = &self.context {
            if self.core_bearer {
                ctx.core_headers_for_epoch(core_epoch).await
            } else {
                Ok(self.headers_from(ctx).await)
            }
        } else {
            Ok(HashMap::new())
        }
    }

    async fn core_request_epoch(&self) -> Option<u64> {
        if self.core_bearer
            && let Some(context) = &self.context
        {
            return Some(context.core_epoch().await);
        }
        None
    }

    async fn ensure_request_scope(&self, core_epoch: Option<u64>) -> Result<()> {
        self.ensure_credential_scope().await?;
        if let (Some(epoch), Some(context)) = (core_epoch, &self.context) {
            context.ensure_core_epoch(epoch).await?;
        }
        Ok(())
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) async fn decode_scoped_json<T: serde::de::DeserializeOwned>(
        &self,
        bytes: &[u8],
        core_epoch: Option<u64>,
    ) -> Result<T> {
        self.ensure_request_scope(core_epoch).await?;
        crate::domain::content::policy::json::from_slice(bytes)
            .map_err(|error| CoreSdkError::system(format!("parse http json failed: {error}")))
    }

    async fn ensure_credential_scope(&self) -> Result<()> {
        match &self.credential_lease {
            Some(lease) => lease.ensure_current().await,
            None => Ok(()),
        }
    }

    fn validate_credential_headers(&self, headers: &HashMap<String, String>) -> Result<()> {
        if self.credential_lease.is_some()
            && headers.keys().any(|name| {
                matches!(
                    name.to_ascii_lowercase().as_str(),
                    "authorization" | "cookie" | "x-user-id" | "x-tenant-id" | "x-session-id"
                )
            })
        {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::InvalidParameter,
                "request headers cannot override the credential owner",
            ));
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::GET,
            RequestTarget::path(path),
            query,
            None::<&()>,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::GET,
            RequestTarget::path(path),
            query,
            None::<&()>,
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::GET,
            RequestTarget::url(url),
            query,
            None::<&()>,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn post<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::POST,
            RequestTarget::path(path),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn post_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::POST,
            RequestTarget::path(path),
            None,
            Some(body),
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn post_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::POST,
            RequestTarget::url(url),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::PUT,
            RequestTarget::path(path),
            None,
            Some(body),
        )
        .await
    }

    /// PUT 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::PUT,
            RequestTarget::path(path),
            None,
            Some(body),
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::PUT,
            RequestTarget::url(url),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_bytes_full_url(
        &self,
        url: &str,
        data: &[u8],
        headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        self.put_bytes_full_url_with_progress(url, data, headers, None)
            .await
    }

    /// 同 [`Self::put_bytes_full_url`]，上传过程中按块回报已发送字节数。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_bytes_full_url_with_progress(
        &self,
        url: &str,
        data: &[u8],
        headers: &HashMap<String, String>,
        on_sent: Option<SentBytesCallback>,
    ) -> Result<HashMap<String, String>> {
        self.ensure_tls_ready()?;
        let client = self.client_for_url(url)?;
        let total = data.len() as u64;
        let mut req = match on_sent.clone() {
            // 流式 body 长度未知，不显式给 Content-Length 就会变成 chunked，
            // 对象存储的预签名 PUT 不接受 chunked。
            Some(on_sent) => client
                .put(url.to_string())
                .body(counted_bytes_body(
                    bytes::Bytes::copy_from_slice(data),
                    on_sent,
                ))
                .header(reqwest::header::CONTENT_LENGTH, total.to_string()),
            None => client.put(url.to_string()).body(data.to_vec()),
        };
        for (key, value) in headers {
            if on_sent.is_some()
                && key.eq_ignore_ascii_case(reqwest::header::CONTENT_LENGTH.as_str())
            {
                continue;
            }
            req = req.header(key, value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http put bytes failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http put bytes status not success: {status}"
            )));
        }
        if let Some(on_sent) = on_sent.as_ref() {
            on_sent(total);
        }
        let mut out = HashMap::new();
        for (key, value) in resp.headers() {
            if let Ok(text) = value.to_str() {
                out.insert(key.as_str().to_string(), text.to_string());
            }
        }
        Ok(out)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_file_full_url(
        &self,
        url: &str,
        path: &std::path::Path,
        content_len: u64,
        headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        self.put_file_full_url_with_progress(url, path, content_len, headers, None)
            .await
    }

    /// 同 [`Self::put_file_full_url`]，边读文件边回报已发送字节数。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_file_full_url_with_progress(
        &self,
        url: &str,
        path: &std::path::Path,
        content_len: u64,
        headers: &HashMap<String, String>,
        on_sent: Option<SentBytesCallback>,
    ) -> Result<HashMap<String, String>> {
        self.ensure_tls_ready()?;
        let client = self.client_for_url(url)?;
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("open upload file failed: {e}")))?;
        let mut req = client.put(url.to_string()).body(match on_sent.clone() {
            Some(on_sent) => counted_file_body(file, on_sent),
            None => reqwest::Body::from(file),
        });
        for (key, value) in headers {
            if !key.eq_ignore_ascii_case(reqwest::header::CONTENT_LENGTH.as_str()) {
                req = req.header(key, value);
            }
        }
        req = req.header(reqwest::header::CONTENT_LENGTH, content_len.to_string());
        let resp = req
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http put file failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http put file status not success: {status}"
            )));
        }
        if let Some(on_sent) = on_sent.as_ref() {
            on_sent(content_len);
        }
        let mut out = HashMap::new();
        for (key, value) in resp.headers() {
            if let Ok(text) = value.to_str() {
                out.insert(key.as_str().to_string(), text.to_string());
            }
        }
        Ok(out)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            query,
            None::<&()>,
        )
        .await
    }

    /// DELETE 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            query,
            None::<&()>,
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::DELETE,
            RequestTarget::url(url),
            query,
            None::<&()>,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_with_body<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_with_body_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            None,
            Some(body),
            headers,
        )
        .await
    }

    /// GET 任意 http(s) URL，返回原始字节（不附加鉴权头，适用于 S3/RustFS 等预签名直链）。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_bytes_direct_url(&self, url: &str) -> Result<Vec<u8>> {
        let resp = self
            .client_for_url(url)?
            .get(url)
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http get bytes failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http get bytes status not success: {status}"
            )));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| CoreSdkError::system(format!("http read body failed: {e}")))
    }

    /// GET 任意 http(s) URL，返回成功响应体流（不附加鉴权头，适用于预签名直链）；调用方负责消费 `bytes_stream`。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_response_direct_url(&self, url: &str) -> Result<reqwest::Response> {
        let resp = self
            .client_for_url(url)?
            .get(url)
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http get stream failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http get stream status not success: {status}"
            )));
        }
        Ok(resp)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn send_bytes(&self, path: &str, data: &[u8]) -> Result<Vec<u8>> {
        let resolved = self.resolve(&RequestTarget::path(path), &[], None).await?;
        let resp = self
            .client_for(&[])?
            .post(resolved.url)
            .body(data.to_vec())
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http send_bytes failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http send_bytes status={status}"
            )));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| CoreSdkError::system(format!("http read bytes failed: {e}")))
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn send_bytes(&self, path: &str, data: &[u8]) -> Result<Vec<u8>> {
        let core_epoch = self.core_request_epoch().await;
        let headers = self.context_headers(core_epoch).await?;
        let url = self
            .resolve(&RequestTarget::path(path), &[], None)
            .await?
            .url;
        self.ensure_request_scope(core_epoch).await?;
        let result = wasm_http::fetch_bytes(
            self.local_tasks,
            "POST",
            url,
            None,
            Some(data.to_vec()),
            Some("application/octet-stream"),
            headers,
            None,
        )
        .await;
        self.ensure_request_scope(core_epoch).await?;
        result
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn get<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json("GET", RequestTarget::path(path), query, None, None)
            .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn get_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json(
            "GET",
            RequestTarget::path(path),
            query,
            None,
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn get_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        wasm_http::fetch_json(
            self.local_tasks,
            "GET",
            url.to_string(),
            query,
            None,
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn post<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "POST",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn post_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "POST",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn post_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        wasm_http::fetch_json(
            self.local_tasks,
            "POST",
            url.to_string(),
            None,
            Some(&body_json),
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn put<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "PUT",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            None,
        )
        .await
    }

    /// PUT 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(target_arch = "wasm32")]
    pub async fn put_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "PUT",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn put_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        wasm_http::fetch_json(
            self.local_tasks,
            "PUT",
            url.to_string(),
            None,
            Some(&body_json),
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn put_bytes_full_url(
        &self,
        url: &str,
        data: &[u8],
        extra_headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        self.put_bytes_full_url_with_progress(url, data, extra_headers, None)
            .await
    }

    /// 同 [`Self::put_bytes_full_url`]；带回调时走 XHR（`fetch` 拿不到上传进度）。
    #[cfg(target_arch = "wasm32")]
    pub async fn put_bytes_full_url_with_progress(
        &self,
        url: &str,
        data: &[u8],
        extra_headers: &HashMap<String, String>,
        on_sent: Option<SentBytesCallback>,
    ) -> Result<HashMap<String, String>> {
        if let Some(on_sent) = on_sent {
            return wasm_http::put_bytes_with_progress(
                self.local_tasks,
                url.to_string(),
                data.to_vec(),
                extra_headers.clone(),
                on_sent,
            )
            .await;
        }
        wasm_http::put_object_bytes(
            self.local_tasks,
            url.to_string(),
            data.to_vec(),
            extra_headers,
            false,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) async fn put_browser_file_part(
        &self,
        url: &str,
        data: &[u8],
        extra_headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        wasm_http::put_object_bytes(
            self.local_tasks,
            url.to_string(),
            data.to_vec(),
            extra_headers,
            true,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json("DELETE", RequestTarget::path(path), query, None, None)
            .await
    }

    /// DELETE 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(target_arch = "wasm32")]
    pub async fn delete_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json(
            "DELETE",
            RequestTarget::path(path),
            query,
            None,
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        wasm_http::fetch_json(
            self.local_tasks,
            "DELETE",
            url.to_string(),
            query,
            None,
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete_with_body<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "DELETE",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete_with_body_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "DELETE",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn get_bytes_direct_url(&self, url: &str) -> Result<Vec<u8>> {
        wasm_http::fetch_bytes(
            self.local_tasks,
            "GET",
            url.to_string(),
            None,
            None,
            None,
            HashMap::new(),
            None,
        )
        .await
    }

    /// 浏览器端的请求循环：与原生同一张重试表（§3.9）。fetch 区分不了「没发出去」与「发出去后
    /// 断了」，只有浏览器报告离线时才确定没发出去；其余网络错误按结果未知处理。
    #[cfg(target_arch = "wasm32")]
    async fn request_wasm_json<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        target: RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<&str>,
        extra_headers: Option<&HashMap<String, String>>,
    ) -> Result<T> {
        let core_epoch = self.core_request_epoch().await;
        let client = self.clone();
        let method = method.to_owned();
        let query = query.cloned();
        let body = body.map(|value| value.as_bytes().to_vec());
        let extra = extra_headers.cloned().unwrap_or_default();
        let (tx, rx) = futures::channel::oneshot::channel();
        (self.local_tasks)(Box::pin(async move {
            let result = client
                .request_wasm_loop(&method, &target, query.as_ref(), body, &extra, core_epoch)
                .await;
            let _ = tx.send(result);
        }));
        let bytes = rx
            .await
            .map_err(|_| CoreSdkError::system("http renewal task dropped"))??;
        self.decode_scoped_json(&bytes, core_epoch).await
    }

    #[cfg(target_arch = "wasm32")]
    async fn request_wasm_loop(
        &self,
        method: &str,
        target: &RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<Vec<u8>>,
        extra: &HashMap<String, String>,
        core_epoch: Option<u64>,
    ) -> Result<Vec<u8>> {
        use super::router::{
            HttpFailure, HttpRetry, classify_status, has_idempotency_key, method_safety,
            network_uncertain, retry_decision,
        };
        self.validate_credential_headers(extra)?;
        let safety = method_safety(method, has_idempotency_key(extra));
        let content_type = body.as_ref().map(|_| "application/json");
        let mut excluded: Vec<u32> = Vec::new();
        let mut pinned: Option<u32> = None;
        let mut retried = false;
        let mut renewed = false;
        loop {
            let resolved = self.resolve(target, &excluded, pinned).await?;
            let headers = self.context_headers(core_epoch).await?;
            let sent = self.core_bearer_in_headers(&headers, extra);
            self.ensure_request_scope(core_epoch).await?;
            let outcome = wasm_http::fetch_bytes(
                self.local_tasks,
                method,
                resolved.url.clone(),
                query,
                body.clone(),
                content_type,
                headers,
                Some(extra),
            )
            .await;
            self.ensure_request_scope(core_epoch).await?;
            let error = match outcome {
                Ok(bytes) => {
                    return Ok(bytes);
                }
                Err(error) => error,
            };
            if !renewed
                && self
                    .renew_after_core_expiry(&error, sent.as_deref(), core_epoch)
                    .await
            {
                renewed = true;
                continue;
            }
            let failure = match error.as_localized().and_then(|error| error.params) {
                // 有 HTTP 状态：服务端给了响应。
                Some(params) if params.contains_key("httpStatus") => {
                    let status = params
                        .get("httpStatus")
                        .and_then(|status| status.parse::<u16>().ok())
                        .unwrap_or(0);
                    classify_status(
                        status,
                        params.get("retryAfter").map(String::as_str),
                        params.get("machineReason").map(String::as_str),
                    )
                }
                _ if error.code() == Some(crate::error::ErrorCode::NetworkUnreachable) => {
                    Some(HttpFailure::ConnectPhase)
                }
                _ => Some(HttpFailure::Uncertain),
            };
            let Some(failure) = failure else {
                return Err(error);
            };
            let error = match failure {
                HttpFailure::Overloaded { retry_after_ms } => {
                    super::router::overloaded_error(error, retry_after_ms)
                }
                _ => error,
            };

            if !self.retry_enabled || retried {
                return Err(error);
            }
            retried = true;
            match retry_decision(safety, failure) {
                HttpRetry::AfterEndpointReplacement => {
                    if let Some(ap) = resolved.revision {
                        excluded.push(ap);
                    }
                }
                HttpRetry::AfterOverload { delay_ms } => {
                    pinned = resolved.revision;
                    flare_im_transport::platform::async_time::sleep(
                        std::time::Duration::from_millis(delay_ms),
                    )
                    .await;
                }
                HttpRetry::AfterBackoff { delay_ms } => {
                    flare_im_transport::platform::async_time::sleep(
                        std::time::Duration::from_millis(delay_ms),
                    )
                    .await;
                }
                HttpRetry::Uncertain => return Err(network_uncertain(method, &resolved.url)),
                HttpRetry::GiveUp => return Err(error),
            }
        }
    }

    /// Only an exact typed expiry reason from a Core request permits one retry.
    async fn renew_after_core_expiry(
        &self,
        error: &CoreSdkError,
        sent: Option<&str>,
        core_epoch: Option<u64>,
    ) -> bool {
        if !self.retry_enabled {
            return false;
        }
        let Some(sent) = sent else {
            return false;
        };
        if !is_core_bearer_expired(error) {
            return false;
        }
        match &self.context {
            Some(context) => match core_epoch {
                Some(epoch) => context
                    .renew_core_bearer_for_epoch(sent, epoch)
                    .await
                    .is_some(),
                None => false,
            },
            None => false,
        }
    }

    /// The Core bearer the request context holds now: after a refresh (SDK-managed tokens, or the host's
    /// `update_access_token`) or a renewal it is the new one. `None` without a context or a bearer.
    pub(crate) async fn current_core_bearer(&self) -> Option<String> {
        self.current_core_bearer_with_epoch()
            .await
            .map(|(token, _)| token)
    }

    /// [`Self::current_core_bearer`] with the credential owner epoch it belongs to, read together so
    /// a later renewal can be fenced to the same owner ([`Self::renew_core_bearer`]).
    pub(crate) async fn current_core_bearer_with_epoch(&self) -> Option<(String, u64)> {
        let core = self.context.as_ref()?.core_auth.read().await;
        (!core.token.trim().is_empty()).then(|| (core.token.clone(), core.epoch))
    }

    /// After Core rejected `rejected` as expired: the bearer to retry with, renewed through the request
    /// context the same way as this client's own requests, for the owner `epoch` captured with the
    /// bearer before the request. `None` without a context, when the owner changed since, or when the
    /// renewal failed.
    pub(crate) async fn renew_core_bearer(&self, rejected: &str, epoch: u64) -> Option<String> {
        self.context
            .as_ref()?
            .renew_core_bearer_for_epoch(rejected, epoch)
            .await
    }

    fn core_bearer_in_headers(
        &self,
        headers: &HashMap<String, String>,
        extra: &HashMap<String, String>,
    ) -> Option<String> {
        if !self.core_bearer
            || extra
                .keys()
                .any(|key| key.eq_ignore_ascii_case("authorization"))
        {
            return None;
        }
        headers
            .get("Authorization")?
            .strip_prefix("Bearer ")
            .filter(|token| !token.trim().is_empty())
            .map(str::to_owned)
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn request<B, T>(
        &self,
        method: reqwest::Method,
        target: RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<&B>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(method, target, query, body, &HashMap::new())
            .await
    }

    /// 请求循环：按服务取接入点、发请求、按 §3.9 决定是否重试（每个请求最多一次；401 续期另算一次），
    /// 结果回写健康簿。
    #[cfg(not(target_arch = "wasm32"))]
    async fn request_with_headers<B, T>(
        &self,
        method: reqwest::Method,
        target: RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<&B>,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        use super::router::{
            HttpFailure, HttpRetry, classify_status, has_idempotency_key, method_safety,
            network_uncertain, retry_decision,
        };
        let core_epoch = self.core_request_epoch().await;
        self.validate_credential_headers(headers)?;
        self.ensure_tls_ready()?;
        let safety = method_safety(method.as_str(), has_idempotency_key(headers));
        let mut excluded: Vec<u32> = Vec::new();
        let mut pinned: Option<u32> = None;
        let mut retried = false;
        let mut renewed = false;
        loop {
            let resolved = self.resolve(&target, &excluded, pinned).await?;
            let context_headers = self.context_headers(core_epoch).await?;
            let sent = self.core_bearer_in_headers(&context_headers, headers);

            self.ensure_request_scope(core_epoch).await?;
            let sent_result = self
                .send_native(
                    method.clone(),
                    &resolved,
                    query,
                    body,
                    &context_headers,
                    headers,
                )
                .await;
            self.ensure_request_scope(core_epoch).await?;
            let (failure, error) = match sent_result {
                // 接入点的钉扎本身无效：这个接入点建不起受信连接，按 TLS 失败换下一个。
                Err(error) => (HttpFailure::Tls, error),
                Ok(Ok(resp)) if resp.status().is_success() => {
                    let result = resp
                        .json()
                        .await
                        .map_err(|e| CoreSdkError::system(format!("parse http json failed: {e}")));
                    self.ensure_request_scope(core_epoch).await?;
                    return result;
                }
                Ok(Ok(resp)) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned);
                    let text = resp.text().await.unwrap_or_default();
                    self.ensure_request_scope(core_epoch).await?;
                    let error = http_error_from_response_status(status, &text);
                    if !renewed
                        && self
                            .renew_after_core_expiry(&error, sent.as_deref(), core_epoch)
                            .await
                    {
                        renewed = true;
                        continue;
                    }
                    let machine_reason = error
                        .as_localized()
                        .and_then(|error| error.params)
                        .and_then(|params| params.get("machineReason").cloned());
                    match classify_status(status, retry_after.as_deref(), machine_reason.as_deref())
                    {
                        Some(failure @ HttpFailure::Overloaded { retry_after_ms }) => (
                            failure,
                            super::router::overloaded_error(error, retry_after_ms),
                        ),
                        Some(failure) => (failure, error),
                        None => {
                            return Err(error);
                        }
                    }
                }
                Ok(Err(error)) => {
                    // 证书或钉扎不符同样发生在连接阶段，单独认出来，健康簿记作 TLS 失败。
                    let failure = if super::router::is_tls_failure(&error) {
                        HttpFailure::Tls
                    } else if error.is_connect() && super::router::is_local_network_failure(&error)
                    {
                        HttpFailure::NoNetworkRoute
                    } else if error.is_connect() {
                        HttpFailure::ConnectPhase
                    } else {
                        HttpFailure::Uncertain
                    };
                    (failure, send_failure(error))
                }
            };

            if !self.retry_enabled || retried {
                return Err(error);
            }
            retried = true;
            match retry_decision(safety, failure) {
                HttpRetry::AfterEndpointReplacement => {
                    if let Some(ap) = resolved.revision {
                        excluded.push(ap);
                    }
                }
                HttpRetry::AfterOverload { delay_ms } => {
                    pinned = resolved.revision;
                    flare_im_transport::platform::async_time::sleep(Duration::from_millis(
                        delay_ms,
                    ))
                    .await;
                }
                HttpRetry::AfterBackoff { delay_ms } => {
                    flare_im_transport::platform::async_time::sleep(Duration::from_millis(
                        delay_ms,
                    ))
                    .await;
                }
                HttpRetry::Uncertain => {
                    return Err(network_uncertain(method.as_str(), &resolved.url));
                }
                HttpRetry::GiveUp => return Err(error),
            }
        }
    }

    /// 外层错误：这个接入点的钉扎无效，没有发请求；内层是 reqwest 的发送结果。
    #[cfg(not(target_arch = "wasm32"))]
    async fn send_native<B>(
        &self,
        method: reqwest::Method,
        resolved: &ResolvedRequest,
        query: Option<&HashMap<String, String>>,
        body: Option<&B>,
        context_headers: &HashMap<String, String>,
        headers: &HashMap<String, String>,
    ) -> Result<std::result::Result<reqwest::Response, reqwest::Error>>
    where
        B: serde::Serialize + ?Sized,
    {
        let client = self.client_for(&[])?;
        let mut req = client.request(method, &resolved.url);
        for (key, value) in context_headers {
            req = req.header(key, value);
        }
        if let Some(q) = query {
            req = req.query(q);
        }
        for (key, value) in headers {
            req = req.header(key, value);
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        let request = match req.build() {
            Ok(request) => request,
            Err(error) => return Ok(Err(error)),
        };
        let first = client.execute(request).await;
        Ok(first)
    }

    /// 本次请求的完整 URL：固定入口直接拼；路由客户端向选路器取接入点。
    async fn resolve(
        &self,
        target: &RequestTarget,
        excluded: &[u32],
        pinned: Option<u32>,
    ) -> Result<ResolvedRequest> {
        match target {
            RequestTarget::Url(url) => Ok(ResolvedRequest {
                url: url.clone(),
                revision: None,
            }),
            RequestTarget::Path(path) => match &self.router {
                None => Ok(ResolvedRequest {
                    url: join_url(&self.base_url, path),
                    revision: None,
                }),
                Some(router) => {
                    let route = router.route(excluded, pinned)?;
                    Ok(ResolvedRequest {
                        url: join_url(&route.base, path),
                        revision: Some(route.revision),
                    })
                }
            },
        }
    }
}

/// 请求目标：服务内路径（按服务路由）或完整 URL（预签名直链等，不路由）。
#[derive(Debug, Clone)]
enum RequestTarget {
    Path(String),
    Url(String),
}

impl RequestTarget {
    fn path(path: &str) -> Self {
        if path.starts_with("http://") || path.starts_with("https://") {
            return Self::Url(path.to_owned());
        }
        Self::Path(path.to_owned())
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn url(url: &str) -> Self {
        Self::Url(url.to_owned())
    }
}

/// 解析好的一次请求：URL、所经接入点（回写健康簿用）与该接入点的 SPKI 钉扎。
struct ResolvedRequest {
    url: String,
    revision: Option<u32>,
}

fn join_url(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}
