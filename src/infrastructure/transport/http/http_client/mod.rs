#[cfg(not(target_arch = "wasm32"))]
mod native_requests;
#[cfg(target_arch = "wasm32")]
mod wasm_requests;

use crate::domain::config::port::ServiceCredentialLease;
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

mod context;
use context::jwt_sub_unverified;
pub use context::{CoreBearerRenewal, HttpRequestContext};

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
    } else if error.is_timeout() {
        CoreSdkError::localized(crate::error::ErrorCode::NetworkTimeout, reason)
    } else {
        CoreSdkError::system(reason)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/transport/http/http_client/tests.rs"]
mod tests;

#[derive(Clone)]
pub struct HttpClient {
    #[cfg(target_arch = "wasm32")]
    local_tasks: crate::domain::session::port::LocalTaskSpawner,
    base_url: String,
    context: Option<Arc<HttpRequestContext>>,
    credential_lease: Option<ServiceCredentialLease>,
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

mod private_transfers;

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
    #[cfg(all(test, not(target_arch = "wasm32")))]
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
    pub fn with_credential_lease(mut self, lease: ServiceCredentialLease) -> Self {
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

    /// 发扩展后端请求前补齐身份（先写显式 user/app，再从本客户端凭据域的 JWT 回填）。
    pub async fn ensure_request_identity(&self, user_id: &str, app_id: &str) {
        if let Some(ctx) = &self.context {
            ctx.ensure_identity(user_id, app_id).await;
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
            headers.insert("x-app-id".into(), credentials.owner.app_id);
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
                    "authorization" | "cookie" | "x-user-id" | "x-app-id" | "x-session-id"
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
            wasm_http::FetchRequest {
                method: "POST",
                url,
                query: None,
                body: Some(data.to_vec()),
                content_type: Some("application/octet-stream"),
                context_headers: headers,
                extra_headers: None,
            },
        )
        .await;
        self.ensure_request_scope(core_epoch).await?;
        result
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
        self.context.as_ref()?.bearer_with_epoch().await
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
