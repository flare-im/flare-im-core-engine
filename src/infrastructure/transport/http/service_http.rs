//! Namespace service routes: the registry, credential scope, interceptors and the raw exchange.
//!
//! The session bearer of a namespace (installed with `HttpRequestContext::set_scoped_context`)
//! goes only to the origin of a route registered with `credential: session` + `trustSession`.
//! Every hop, including the target an interceptor rewrote and each redirect, is judged by the
//! origin it is actually sent to.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::{Arc, PoisonError, RwLock};

use flare_access_contract::ParsedUrl;

use super::HttpClient;
use super::http_client::HttpRequestContext;
use super::router::{CoreHttpService, HttpRouter};
use super::service_transfer::{ActiveTransfers, ServiceBody, ServiceTransfer, cancelled};
use crate::domain::config::{CoreEndpoints, RouteCredential, ServiceRoute};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::link::ConnectionRuntime;

/// Request headers the SDK injects; callers cannot set them.
const IDENTITY_HEADERS: [&str; 4] = ["x-user-id", "x-tenant-id", "x-session-id", "cookie"];
const MAX_REDIRECTS: usize = 5;

/// A request as interceptors see it: before credentials are injected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequestParts {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
}

/// A raw response: every header except `Set-Cookie`, and the body as sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponseParts {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// Host-registered request hook: change headers, sign, or answer without sending.
pub trait HttpInterceptor: Send + Sync {
    /// `namespace` is the route the request belongs to, if any.
    fn on_request(
        &self,
        namespace: Option<&str>,
        request: &mut HttpRequestParts,
    ) -> Option<HttpResponseParts>;
}

/// Supplies the bearer of a `delegated` or `host` route.
#[async_trait::async_trait]
pub trait RouteTokenProvider: Send + Sync {
    /// A bearer for `namespace` bound to `audience`, the origin the request goes to.
    async fn token(&self, namespace: &str, audience: &str) -> Result<String>;
}

/// Where a request goes: a route id with a relative path, or a full URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceTarget {
    Route { id: String, path: String },
    Url(String),
}

#[derive(Debug, Clone)]
pub struct ServiceRequest {
    pub target: ServiceTarget,
    pub method: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
    /// Overrides the route's credential; `session` is still limited to trusted origins.
    pub credential: Option<RouteCredential>,
    /// For a full URL: treat it as this route's request.
    pub as_route: Option<String>,
    pub timeout_ms: Option<u64>,
}

struct RegisteredRoute {
    route: ServiceRoute,
    tokens: Option<Arc<dyn RouteTokenProvider>>,
}

/// Registered routes and interceptors of one initialized client.
#[derive(Default)]
pub(crate) struct ServiceRoutes {
    routes: RwLock<BTreeMap<String, Arc<RegisteredRoute>>>,
    interceptors: RwLock<Vec<(String, Arc<dyn HttpInterceptor>)>>,
    transfers: ActiveTransfers,
}

impl ServiceRoutes {
    pub(crate) fn register(
        &self,
        namespace: &str,
        route: ServiceRoute,
        tokens: Option<Arc<dyn RouteTokenProvider>>,
    ) {
        write(&self.routes).insert(
            namespace.to_owned(),
            Arc::new(RegisteredRoute { route, tokens }),
        );
    }

    pub(crate) fn unregister(&self, namespace: &str) -> bool {
        write(&self.routes).remove(namespace).is_some()
    }

    fn get(&self, namespace: &str) -> Option<Arc<RegisteredRoute>> {
        read(&self.routes).get(namespace).cloned()
    }

    /// The registered base, else the address group's entry for `namespace`.
    pub(crate) fn base_url(&self, namespace: &str, endpoints: &CoreEndpoints) -> Option<String> {
        self.get(namespace)
            .and_then(|registered| registered.route.base_url.clone())
            .or_else(|| endpoints.service_base_urls.get(namespace).cloned())
    }

    /// The session hook: only origins of trusted session routes receive the session bearer.
    pub(crate) fn session_allowed(&self, url: &str, endpoints: &CoreEndpoints) -> bool {
        let Some(target) = origin(url) else {
            return false;
        };
        read(&self.routes).iter().any(|(namespace, registered)| {
            registered.route.credential == RouteCredential::Session
                && registered.route.trust_session
                && self
                    .base_url(namespace, endpoints)
                    .and_then(|base| origin(&base))
                    .is_some_and(|trusted| trusted == target)
        })
    }

    /// The route whose base has the origin of `url`, if one is registered.
    fn route_for_origin(&self, url: &str, endpoints: &CoreEndpoints) -> Option<String> {
        let target = origin(url)?;
        let routes: Vec<String> = read(&self.routes).keys().cloned().collect();
        routes.into_iter().find(|namespace| {
            self.base_url(namespace, endpoints)
                .and_then(|base| origin(&base))
                .is_some_and(|base| base == target)
        })
    }

    fn add_interceptor(&self, scope: String, interceptor: Arc<dyn HttpInterceptor>) {
        write(&self.interceptors).push((scope, interceptor));
    }

    fn interceptors_for(&self, namespace: Option<&str>) -> Vec<Arc<dyn HttpInterceptor>> {
        read(&self.interceptors)
            .iter()
            .filter(|(scope, _)| scope == "*" || Some(scope.as_str()) == namespace)
            .map(|(_, interceptor)| interceptor.clone())
            .collect()
    }
}

/// Generic HTTP over namespace routes. Host handles register routes and interceptors;
/// a handle bound to one namespace (from an extension context) can only use that route
/// and full URLs.
#[derive(Clone)]
pub struct ServiceHttp {
    connection: Arc<ConnectionRuntime>,
    context: Arc<HttpRequestContext>,
    transport: HttpClient,
    bound: Option<String>,
}

impl ServiceHttp {
    /// `transport` carries the TLS roots and the request context; it is used anonymously.
    pub(crate) fn new(connection: Arc<ConnectionRuntime>, transport: &HttpClient) -> Result<Self> {
        let context = transport.request_context().ok_or_else(|| {
            config_error("the HTTP context is not initialised; call init first".into())
        })?;
        Ok(Self {
            connection,
            context,
            transport: transport.anonymous_clone(),
            bound: None,
        })
    }

    /// A handle limited to the route of `namespace`.
    pub(crate) fn bound_to(&self, namespace: &str) -> Self {
        Self {
            bound: Some(namespace.to_owned()),
            ..self.clone()
        }
    }

    /// The namespace this handle is bound to; `None` for the host handle.
    pub fn namespace(&self) -> Option<&str> {
        self.bound.as_deref()
    }

    fn router(&self, namespace: &str) -> HttpRouter {
        HttpRouter::new(
            self.connection.clone(),
            CoreHttpService::Namespace(namespace.to_owned()),
        )
    }

    fn host_only(&self) -> Result<()> {
        match &self.bound {
            None => Ok(()),
            Some(namespace) => Err(denied(format!(
                "routes and interceptors are registered by host code, not by {namespace}"
            ))),
        }
    }

    fn may_use(&self, namespace: &str) -> Result<()> {
        match &self.bound {
            Some(bound) if bound != namespace => Err(denied(format!(
                "{bound} cannot send through route {namespace}"
            ))),
            _ => Ok(()),
        }
    }

    /// The base URL route `id` resolves to now: its registered base, else
    /// `endpoints.serviceBaseUrls[id]`. Missing → `ConfigurationError`.
    pub fn route_base(&self, id: &str) -> Result<String> {
        self.may_use(id)?;
        Ok(self.router(id).route(&[], None)?.base)
    }

    /// Register or replace the route of `namespace`. Host code only.
    pub fn register_route(
        &self,
        namespace: &str,
        route: ServiceRoute,
        tokens: Option<Arc<dyn RouteTokenProvider>>,
    ) -> Result<()> {
        self.host_only()?;
        self.router(namespace)
            .register_route(namespace, route, tokens)
    }

    /// Remove the route of `namespace`; false when none was registered. Host code only.
    pub fn unregister_route(&self, namespace: &str) -> Result<bool> {
        self.host_only()?;
        Ok(self.router(namespace).unregister_route(namespace))
    }

    /// Add an interceptor for route `scope` or `"*"` (every request). Host code only.
    pub fn add_interceptor(
        &self,
        scope: &str,
        interceptor: Arc<dyn HttpInterceptor>,
    ) -> Result<()> {
        self.host_only()?;
        if scope != "*" && !crate::domain::config::is_route_id(scope) {
            return Err(config_error(format!("invalid interceptor scope: {scope}")));
        }
        self.connection
            .service_routes
            .add_interceptor(scope.to_owned(), interceptor);
        Ok(())
    }

    /// Whether a request finally sent to `url` may carry the session bearer.
    pub fn session_allowed(&self, url: &str) -> bool {
        self.connection.endpoint_store().is_ok_and(|store| {
            self.connection
                .service_routes
                .session_allowed(url, &store.snapshot().endpoints)
        })
    }

    /// Send one request. Missing route → `ConfigurationError`; unreachable address →
    /// `ServiceUnavailable`; failed token → `AuthenticationFailed`. Never falls back to another route.
    pub async fn request(&self, request: ServiceRequest) -> Result<HttpResponseParts> {
        self.request_with(request, ServiceTransfer::default()).await
    }

    /// [`Self::request`] with a streamed or multipart body, progress, a download target and a
    /// cancel id. Interceptors see `body: None` for a streamed body (its `Content-Type` is set).
    pub async fn request_with(
        &self,
        request: ServiceRequest,
        transfer: ServiceTransfer,
    ) -> Result<HttpResponseParts> {
        let Some(id) = transfer.transfer_id.clone() else {
            return self.exchange(request, transfer).await;
        };
        let (handle, registration) = futures::future::AbortHandle::new_pair();
        let _active =
            self.connection
                .service_routes
                .transfers
                .admit(self.bound.as_deref(), &id, handle)?;
        futures::future::Abortable::new(self.exchange(request, transfer), registration)
            .await
            .unwrap_or_else(|_| Err(cancelled()))
    }

    /// Stop the transfer started with `transfer_id` on this handle; false when none runs.
    pub fn cancel_transfer(&self, transfer_id: &str) -> bool {
        self.connection
            .service_routes
            .transfers
            .cancel(self.bound.as_deref(), transfer_id)
    }

    async fn exchange(
        &self,
        request: ServiceRequest,
        mut transfer: ServiceTransfer,
    ) -> Result<HttpResponseParts> {
        if request.body.is_some() && transfer.body.is_some() {
            return Err(invalid(
                "a request carries either bytes or a streamed body, not both".into(),
            ));
        }
        if self.connection.network_unavailable() {
            return Err(unavailable(
                "the platform reports no network connection".into(),
            ));
        }
        let endpoints = self
            .connection
            .endpoint_store()?
            .snapshot()
            .endpoints
            .clone();
        let dev = self.connection.development_mode();
        let routes = &self.connection.service_routes;
        let (namespace, url) = match &request.target {
            ServiceTarget::Route { id, path } => {
                self.may_use(id)?;
                let base = self.router(id).route(&[], None)?.base;
                (Some(id.clone()), join(&base, path))
            }
            ServiceTarget::Url(url) => {
                let namespace = match &request.as_route {
                    Some(id) => {
                        self.may_use(id)?;
                        if routes.get(id).is_none() {
                            return Err(config_error(format!(
                                "service route {id} is not registered"
                            )));
                        }
                        Some(id.clone())
                    }
                    None => routes.route_for_origin(url, &endpoints),
                };
                (namespace, url.clone())
            }
        };
        let registered = namespace.as_deref().and_then(|id| routes.get(id));
        let route = registered
            .as_ref()
            .map(|r| r.route.clone())
            .unwrap_or_default();
        let credential = request.credential.unwrap_or(route.credential);
        if credential == RouteCredential::Session && namespace.is_none() {
            return Err(denied(
                "the session credential needs a trusted route".into(),
            ));
        }

        let mut parts = HttpRequestParts {
            method: request.method.to_ascii_uppercase(),
            url,
            headers: caller_headers(&route, &request.headers, credential),
            body: request.body.clone(),
        };
        prepare_body(&mut parts, &mut transfer)?;
        for interceptor in routes.interceptors_for(namespace.as_deref()) {
            if let Some(answer) = interceptor.on_request(namespace.as_deref(), &mut parts) {
                return Ok(without_set_cookie(answer));
            }
        }
        let route_origin = namespace
            .as_deref()
            .and_then(|id| routes.base_url(id, &endpoints))
            .and_then(|base| origin(&base));
        check_target(
            &parts.url,
            dev,
            route.allow_private_network,
            route_origin.as_deref(),
        )?;
        if credential == RouteCredential::Session && !routes.session_allowed(&parts.url, &endpoints)
        {
            return Err(denied(format!(
                "the session credential is not sent to {}",
                origin(&parts.url).unwrap_or_default()
            )));
        }
        let credentials = self
            .credentials(
                namespace.as_deref(),
                credential,
                registered.as_deref(),
                &parts.url,
            )
            .await?;
        let exchange = Exchange {
            routes,
            endpoints: &endpoints,
            dev,
            route: &route,
            credential,
            credentials,
            credential_origin: origin(&parts.url),
            route_origin,
            timeout: std::time::Duration::from_millis(
                request
                    .timeout_ms
                    .or(route.timeout_ms)
                    .unwrap_or(super::HTTP_REQUEST_TIMEOUT.as_millis() as u64),
            ),
        };
        self.send(parts, &exchange, &transfer).await
    }

    /// The injected headers for the target origin; computed after the interceptors ran.
    async fn credentials(
        &self,
        namespace: Option<&str>,
        credential: RouteCredential,
        registered: Option<&RegisteredRoute>,
        url: &str,
    ) -> Result<HashMap<String, String>> {
        let mut headers = HashMap::new();
        match credential {
            RouteCredential::None => {}
            RouteCredential::Session => {
                headers = self.context.build_scoped_headers(namespace).await;
            }
            RouteCredential::Delegated | RouteCredential::Host => {
                let (Some(namespace), Some(tokens)) =
                    (namespace, registered.and_then(|r| r.tokens.clone()))
                else {
                    return Err(unauthenticated("the route has no token provider".into()));
                };
                let audience = origin(url).unwrap_or_default();
                let token = tokens
                    .token(namespace, &audience)
                    .await
                    .map_err(|error| unauthenticated(format!("route token: {error}")))?;
                if token.trim().is_empty() {
                    return Err(unauthenticated(
                        "the route token provider returned no token".into(),
                    ));
                }
                headers.insert("Authorization".into(), format!("Bearer {}", token.trim()));
            }
        }
        Ok(headers)
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn send(
        &self,
        mut parts: HttpRequestParts,
        exchange: &Exchange<'_>,
        transfer: &ServiceTransfer,
    ) -> Result<HttpResponseParts> {
        let mut streamed = transfer.body.clone();
        self.transport.ensure_tls_ready()?;
        for _ in 0..=MAX_REDIRECTS {
            let on_route = origin(&parts.url) == exchange.route_origin;
            let pins = if on_route {
                exchange.route.pins.as_slice()
            } else {
                &[]
            };
            let client = self.transport.client_for(pins)?;
            let method = reqwest::Method::from_bytes(parts.method.as_bytes())
                .map_err(|_| invalid(format!("invalid HTTP method {}", parts.method)))?;
            let mut builder = client.request(method, &parts.url).timeout(exchange.timeout);
            for (name, value) in &parts.headers {
                builder = builder.header(name, value);
            }
            for (name, value) in exchange.credentials_for(&parts.url) {
                builder = builder.header(name, value);
            }
            let mut sent_total = parts.body.as_ref().map(|body| body.len() as u64);
            if let Some(body) = &streamed {
                let boundary = parts
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                    .and_then(|(_, value)| super::service_transfer::boundary_of(value));
                let (body, len) = super::service_transfer::native::body(
                    body,
                    boundary,
                    transfer.on_upload.clone(),
                )
                .await?;
                builder = builder
                    .header(reqwest::header::CONTENT_LENGTH, len.to_string())
                    .body(body);
                sent_total = Some(len);
            } else if let Some(body) = &parts.body {
                builder = builder.body(body.clone());
            }
            let response = builder.send().await.map_err(|error| {
                if error.is_connect() || super::router::is_tls_failure(&error) {
                    unavailable(format!("{} is unavailable: {error}", parts.url))
                } else {
                    super::http_client::send_failure(error)
                }
            })?;
            let status = response.status().as_u16();
            let headers: BTreeMap<String, String> = response
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
                })
                .collect();
            if let Some(next) = redirect_target(status, &parts.url, &headers) {
                exchange.check_hop(&next)?;
                if status == 303 || (matches!(status, 301 | 302) && parts.method == "POST") {
                    parts.method = "GET".into();
                    parts.body = None;
                    streamed = None;
                }
                parts.url = next;
                continue;
            }
            if let (Some(on_upload), Some(total)) = (&transfer.on_upload, sent_total) {
                on_upload(total);
            }
            let body = receive(response, transfer).await?;
            return Ok(without_set_cookie(HttpResponseParts {
                status,
                headers,
                body,
            }));
        }
        Err(unavailable(format!("more than {MAX_REDIRECTS} redirects")))
    }

    // shortcut: browsers hide redirect targets from fetch, so a redirect fails the request
    // (RequestRedirect::Error) instead of being re-judged; pins are the browser's TLS concern.
    #[cfg(target_arch = "wasm32")]
    async fn send(
        &self,
        parts: HttpRequestParts,
        exchange: &Exchange<'_>,
        transfer: &ServiceTransfer,
    ) -> Result<HttpResponseParts> {
        let sent_total = parts.body.as_ref().map(|body| body.len() as u64);
        let mut headers: HashMap<String, String> = parts.headers.into_iter().collect();
        headers.extend(exchange.credentials_for(&parts.url));
        let (status, headers, body) = super::http_client_wasm::fetch_raw(
            &parts.method,
            parts.url,
            headers,
            parts.body,
            exchange.timeout,
        )
        .await?;
        // shortcut: fetch reports no progress, so each side reports once, when complete.
        if let (Some(on_upload), Some(total)) = (&transfer.on_upload, sent_total) {
            on_upload(total);
        }
        if let Some(on_download) = &transfer.on_download {
            on_download(crate::domain::FileDownloadProgress {
                downloaded: body.len() as u64,
                total: Some(body.len() as u64),
            });
        }
        Ok(without_set_cookie(HttpResponseParts {
            status,
            headers: headers.into_iter().collect(),
            body,
        }))
    }
}

/// What every hop of one request shares.
struct Exchange<'a> {
    routes: &'a ServiceRoutes,
    endpoints: &'a CoreEndpoints,
    dev: bool,
    route: &'a ServiceRoute,
    credential: RouteCredential,
    credentials: HashMap<String, String>,
    /// The origin the credentials were issued for.
    credential_origin: Option<String>,
    route_origin: Option<String>,
    timeout: std::time::Duration,
}

impl Exchange<'_> {
    /// Credentials for one hop, judged again by that hop's origin.
    fn credentials_for(&self, url: &str) -> HashMap<String, String> {
        let allowed = match self.credential {
            RouteCredential::None => false,
            RouteCredential::Session => self.routes.session_allowed(url, self.endpoints),
            RouteCredential::Delegated | RouteCredential::Host => {
                origin(url).is_some() && origin(url) == self.credential_origin
            }
        };
        if allowed {
            self.credentials.clone()
        } else {
            HashMap::new()
        }
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn check_hop(&self, url: &str) -> Result<()> {
        check_target(
            url,
            self.dev,
            self.route.allow_private_network,
            self.route_origin.as_deref(),
        )
    }
}

/// Route defaults, then the caller's headers, minus the ones the SDK injects.
fn caller_headers(
    route: &ServiceRoute,
    headers: &BTreeMap<String, String>,
    credential: RouteCredential,
) -> BTreeMap<String, String> {
    let caller_authorization = matches!(credential, RouteCredential::Host | RouteCredential::None);
    let mut merged = route.headers.clone();
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        if IDENTITY_HEADERS.contains(&lower.as_str())
            || (lower == "authorization" && !caller_authorization)
        {
            tracing::warn!(header = %lower, "ignored an SDK-injected header set by the caller");
            continue;
        }
        merged.retain(|existing, _| !existing.eq_ignore_ascii_case(name));
        merged.insert(name.clone(), value.clone());
    }
    merged
}

/// `https` only (`http` in development); loopback, private and link-local hosts are
/// refused unless the route allows them or the URL is on the route's own origin.
fn check_target(
    url: &str,
    dev: bool,
    allow_private: bool,
    route_origin: Option<&str>,
) -> Result<()> {
    let parsed = ParsedUrl::parse(url).map_err(|_| invalid(format!("invalid URL: {url}")))?;
    let scheme_ok = parsed.scheme() == "https" || (dev && parsed.scheme() == "http");
    if !scheme_ok {
        return Err(invalid(format!("{} URLs are not allowed", parsed.scheme())));
    }
    if allow_private || route_origin.is_some_and(|base| origin(url).as_deref() == Some(base)) {
        return Ok(());
    }
    // shortcut: judges the literal host only; a public name resolving to a private address
    // passes. Upgrade to a resolver-level check if routes ever take tenant-supplied hosts.
    let private = match parsed.ip() {
        Some(IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        Some(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
        }
        None => {
            let host = parsed.host_str().trim_end_matches('.');
            host == "localhost" || host.ends_with(".localhost")
        }
    };
    if private {
        return Err(denied(format!(
            "{} is a private network address",
            parsed.host_str()
        )));
    }
    Ok(())
}

fn origin(url: &str) -> Option<String> {
    let parsed = ParsedUrl::parse(url).ok()?;
    Some(match parsed.port() {
        Some(port) => format!("{}://{}:{port}", parsed.scheme(), parsed.host_str()),
        None => format!("{}://{}", parsed.scheme(), parsed.host_str()),
    })
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn redirect_target(status: u16, from: &str, headers: &BTreeMap<String, String>) -> Option<String> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = headers.get("location")?.trim();
    if location.starts_with("https://") || location.starts_with("http://") {
        return Some(location.to_owned());
    }
    // shortcut: only absolute and origin-relative locations; others end the redirect chain.
    if !location.starts_with('/') || location.starts_with("//") {
        return None;
    }
    Some(format!("{}{location}", origin(from)?))
}

fn join(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn without_set_cookie(mut response: HttpResponseParts) -> HttpResponseParts {
    response
        .headers
        .retain(|name, _| !name.eq_ignore_ascii_case("set-cookie"));
    response
}

fn read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

/// The response body: into memory, or streamed into `download_to` through a hidden
/// temporary sibling renamed on success (removed on any failure or cancellation).
#[cfg(not(target_arch = "wasm32"))]
async fn receive(response: reqwest::Response, transfer: &ServiceTransfer) -> Result<Vec<u8>> {
    use futures_util::StreamExt as _;
    use tokio::io::AsyncWriteExt as _;

    let total = response.content_length();
    let report = |downloaded: u64| {
        if let Some(on_download) = &transfer.on_download {
            on_download(crate::domain::FileDownloadProgress { downloaded, total });
        }
    };
    let Some(dest) = &transfer.download_to else {
        if transfer.on_download.is_none() {
            return Ok(response
                .bytes()
                .await
                .map_err(super::http_client::send_failure)?
                .to_vec());
        }
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            body.extend_from_slice(&chunk.map_err(super::http_client::send_failure)?);
            report(body.len() as u64);
        }
        return Ok(body);
    };
    let name = dest
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".into());
    let temp = dest.with_file_name(format!(".{name}.flaredownload"));
    // Removes the temporary file unless the download completed and was renamed.
    struct Cleanup<'a>(&'a std::path::Path, bool);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            if !self.1 {
                let _ = std::fs::remove_file(self.0); // best effort: the file may not exist yet
            }
        }
    }
    let mut cleanup = Cleanup(&temp, false);
    let io = |e: std::io::Error| {
        CoreSdkError::localized(
            ErrorCode::OperationFailed,
            format!("download write failed: {e}"),
        )
    };
    let mut file = tokio::fs::File::create(&temp).await.map_err(io)?;
    let mut downloaded = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(super::http_client::send_failure)?;
        file.write_all(&chunk).await.map_err(io)?;
        downloaded += chunk.len() as u64;
        report(downloaded);
    }
    file.flush().await.map_err(io)?;
    drop(file);
    tokio::fs::rename(&temp, dest).await.map_err(io)?;
    cleanup.1 = true;
    Ok(Vec::new())
}

/// Sets the streamed body's `Content-Type` (unless the caller set one) so interceptors see it;
/// in the browser a multipart body becomes bytes here and files are refused.
fn prepare_body(parts: &mut HttpRequestParts, transfer: &mut ServiceTransfer) -> Result<()> {
    let content_type = match &transfer.body {
        None => None,
        Some(ServiceBody::File { content_type, .. }) => content_type.clone(),
        #[cfg(not(target_arch = "wasm32"))]
        Some(ServiceBody::Multipart(_)) => None,
        #[cfg(target_arch = "wasm32")]
        Some(ServiceBody::Multipart(form)) => {
            let (body, content_type) = super::service_transfer::multipart_in_memory(form)?;
            parts.body = Some(body);
            transfer.body = None;
            Some(content_type)
        }
    };
    #[cfg(target_arch = "wasm32")]
    if matches!(transfer.body, Some(ServiceBody::File { .. })) || transfer.download_to.is_some() {
        return Err(super::service_transfer::native_only(
            "file bodies and downloads",
        ));
    }
    // A multipart body is cut with the boundary of the Content-Type the SDK sets here;
    // the native body builder reads it back from the headers that are finally sent.
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(transfer.body, Some(ServiceBody::Multipart(_))) {
        parts
            .headers
            .retain(|name, _| !name.eq_ignore_ascii_case("content-type"));
        parts.headers.insert(
            "Content-Type".into(),
            super::service_transfer::multipart_content_type(),
        );
    }
    if let Some(content_type) = content_type
        && !parts
            .headers
            .keys()
            .any(|name| name.eq_ignore_ascii_case("content-type"))
    {
        parts.headers.insert("Content-Type".into(), content_type);
    }
    Ok(())
}

fn config_error(reason: String) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::ConfigurationError, reason)
}
fn unavailable(reason: String) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::ServiceUnavailable, reason)
}
fn unauthenticated(reason: String) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::AuthenticationFailed, reason)
}
fn denied(reason: String) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::PermissionDenied, reason)
}
fn invalid(reason: String) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, reason)
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/service_http_tests.rs"]
mod tests;
