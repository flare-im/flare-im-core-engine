//! Namespace service routes: the registry, credential scope, interceptors and the raw exchange.
//!
//! A request's leased session bearer goes only to its originating trusted route origin.
//! Every hop, including the target an interceptor rewrote and each redirect, is judged by the
//! origin it is actually sent to.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
#[cfg(any(target_arch = "wasm32", test))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use flare_im_core_protocol::access::ParsedUrl;

use super::HttpClient;
use super::router::{CoreHttpService, HttpRouter};
use super::service_transfer::{ActiveTransfers, cancelled};
use crate::domain::config::port::{
    HttpInterceptor, HttpRequestParts, HttpResponseParts, RouteTokenProvider, ServiceBody,
    ServiceCredentialLease, ServiceHttpPort, ServiceRequest, ServiceTarget, ServiceTransfer,
};
use crate::domain::config::{CoreEndpoints, RouteCredential, ServiceRoute};
use crate::domain::link::port::LinkEndpoints;
use crate::domain::session::port::SessionScope;
use crate::error::{CoreSdkError, ErrorCode, Result};

/// Request headers the SDK injects; callers cannot set them.
const IDENTITY_HEADERS: [&str; 4] = ["x-user-id", "x-app-id", "x-session-id", "cookie"];
const MAX_REDIRECTS: usize = 5;

struct RegisteredRoute {
    route: ServiceRoute,
    tokens: Option<Arc<dyn RouteTokenProvider>>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl RegisteredRoute {
    fn fixed_session_base(&self) -> Option<&str> {
        let route = &self.route;
        (route.credential == RouteCredential::Session && route.trust_session)
            .then_some(route.base_url.as_deref())
            .flatten()
    }
}

/// Registered routes and interceptors of one initialized client.
#[derive(Default)]
pub(crate) struct ServiceRoutes {
    routes: RwLock<BTreeMap<String, Arc<RegisteredRoute>>>,
    #[cfg(any(target_arch = "wasm32", test))]
    deployment_routes_sealed: AtomicBool,
    interceptors: RwLock<Vec<(String, Arc<dyn HttpInterceptor>)>>,
    transfers: ActiveTransfers,
}

impl ServiceRoutes {
    /// Freeze fixed session gateways when the first Web account opens its deployment.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn seal_fixed_session_bases(&self) -> BTreeMap<String, String> {
        let routes = read(&self.routes);
        // The routes lock orders the seal and snapshot with registration changes.
        self.deployment_routes_sealed.store(true, Ordering::Relaxed);
        routes
            .iter()
            .filter_map(|(name, route)| {
                Some((name.clone(), route.fixed_session_base()?.to_owned()))
            })
            .collect()
    }

    pub(crate) fn register(
        &self,
        namespace: &str,
        route: ServiceRoute,
        tokens: Option<Arc<dyn RouteTokenProvider>>,
    ) -> Result<()> {
        self.update_registration(namespace, Some(Arc::new(RegisteredRoute { route, tokens })))
            .map(|_| ())
    }

    pub(crate) fn unregister(&self, namespace: &str) -> Result<bool> {
        self.update_registration(namespace, None)
    }

    fn update_registration(
        &self,
        namespace: &str,
        next: Option<Arc<RegisteredRoute>>,
    ) -> Result<bool> {
        let mut routes = write(&self.routes);
        #[cfg(any(target_arch = "wasm32", test))]
        if self.deployment_routes_sealed.load(Ordering::Relaxed)
            && routes
                .get(namespace)
                .and_then(|route| route.fixed_session_base())
                != next
                    .as_deref()
                    .and_then(RegisteredRoute::fixed_session_base)
        {
            return Err(config_error(format!(
                "fixed session route {namespace} belongs to the current deployment; log out and initialize to change it"
            )));
        }
        Ok(match next {
            Some(route) => routes.insert(namespace.to_owned(), route).is_some(),
            None => routes.remove(namespace).is_some(),
        })
    }

    fn get(&self, namespace: &str) -> Option<Arc<RegisteredRoute>> {
        read(&self.routes).get(namespace).cloned()
    }

    /// The registered base, else the address group's entry for `namespace`.
    pub(crate) fn base_url(
        &self,
        namespace: &str,
        endpoints: Option<&CoreEndpoints>,
    ) -> Option<String> {
        self.get(namespace)
            .and_then(|registered| registered.route.base_url.clone())
            .or_else(|| endpoints?.service_base_urls.get(namespace).cloned())
    }

    fn validate_session_target(
        &self,
        credential: RouteCredential,
        namespace: Option<&str>,
        url: &str,
        endpoints: Option<&CoreEndpoints>,
        lease: Option<&ServiceCredentialLease>,
    ) -> Result<()> {
        if credential == RouteCredential::Session {
            if namespace.is_none() || !self.session_allowed(url, endpoints) {
                return Err(denied(
                    "the session credential needs a trusted route origin".into(),
                ));
            }
            if lease.is_none() {
                return Err(unauthenticated(
                    "a session request requires a credential lease".into(),
                ));
            }
        }
        Ok(())
    }

    /// The session hook: only origins of trusted session routes receive the session bearer.
    pub(crate) fn session_allowed(&self, url: &str, endpoints: Option<&CoreEndpoints>) -> bool {
        let Some(target) = origin(url) else {
            return false;
        };
        read(&self.routes).iter().any(|(namespace, registered)| {
            registered.route.credential == RouteCredential::Session
                && registered.route.trust_session
                && registered
                    .route
                    .base_url
                    .as_deref()
                    .or_else(|| {
                        endpoints?
                            .service_base_urls
                            .get(namespace)
                            .map(String::as_str)
                    })
                    .and_then(origin)
                    .is_some_and(|trusted| trusted == target)
        })
    }

    /// The route whose base has the origin of `url`, if one is registered.
    fn route_for_origin(&self, url: &str, endpoints: Option<&CoreEndpoints>) -> Option<String> {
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
pub(crate) struct ServiceHttpAdapter {
    connection: Arc<dyn LinkEndpoints>,
    routes: Arc<ServiceRoutes>,
    transport: HttpClient,
    bound: Option<String>,
    session: Option<Arc<dyn SessionScope>>,
    #[cfg(not(target_arch = "wasm32"))]
    tasks: &'static dyn crate::domain::session::port::TaskSpawner,
}

impl ServiceHttpAdapter {
    /// `transport` supplies TLS and platform execution to each exchange.
    pub(crate) fn new(
        connection: Arc<dyn LinkEndpoints>,
        routes: Arc<ServiceRoutes>,
        transport: &HttpClient,
        #[cfg(not(target_arch = "wasm32"))]
        tasks: &'static dyn crate::domain::session::port::TaskSpawner,
    ) -> Self {
        Self {
            connection,
            routes,
            transport: transport.anonymous_clone(),
            bound: None,
            session: None,
            #[cfg(not(target_arch = "wasm32"))]
            tasks,
        }
    }

    fn router(&self, namespace: &str) -> HttpRouter {
        HttpRouter::new(
            self.connection.clone(),
            self.routes.clone(),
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

    fn retired_account() -> CoreSdkError {
        CoreSdkError::localized(ErrorCode::NotConnected, "extension account retired")
    }

    fn request_route(
        &self,
        request: &ServiceRequest,
        endpoints: Option<&CoreEndpoints>,
    ) -> Result<Option<String>> {
        let namespace = match &request.target {
            ServiceTarget::Route { id, .. } => Some(id.clone()),
            ServiceTarget::Url(url) => match &request.as_route {
                Some(id) if self.routes.get(id).is_none() => {
                    return Err(config_error(format!(
                        "service route {id} is not registered"
                    )));
                }
                Some(id) => Some(id.clone()),
                None => self.routes.route_for_origin(url, endpoints),
            },
        };
        if let Some(id) = &namespace {
            self.may_use(id)?;
        }
        Ok(namespace)
    }

    async fn exchange(
        &self,
        request: ServiceRequest,
        mut transfer: ServiceTransfer,
        lease: Option<&ServiceCredentialLease>,
    ) -> Result<HttpResponseParts> {
        if request.body.is_some() && transfer.body.is_some() {
            return Err(invalid(
                "a request carries either bytes or a streamed body, not both".into(),
            ));
        }
        if self.connection.network_unavailable() {
            return Err(CoreSdkError::localized(
                ErrorCode::NetworkUnreachable,
                "the platform reports no network connection",
            ));
        }
        let snapshot = self.connection.endpoint_snapshot().ok();
        let endpoints = snapshot.as_ref().map(|snapshot| &snapshot.endpoints);
        let dev = self.connection.allows_cleartext();
        let routes = &self.routes;
        let namespace = self.request_route(&request, endpoints)?;
        let url = match &request.target {
            ServiceTarget::Route { id, path } => {
                let base = routes
                    .base_url(id, endpoints)
                    .ok_or_else(|| config_error(format!("service route {id} has no address")))?;
                join(&base, path)
            }
            ServiceTarget::Url(url) => url.clone(),
        };
        let registered = namespace.as_deref().and_then(|id| routes.get(id));
        let route = registered
            .as_ref()
            .map(|r| r.route.clone())
            .unwrap_or_default();
        let credential = request.credential.unwrap_or(route.credential);
        routes.validate_session_target(credential, namespace.as_deref(), &url, endpoints, lease)?;
        let initial_origin = origin(&url);
        if let Some(lease) = lease {
            lease.ensure_current().await?;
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
                if let Some(lease) = lease {
                    lease.ensure_current().await?;
                }
                return Ok(without_set_cookie(answer));
            }
        }
        let route_origin = namespace
            .as_deref()
            .and_then(|id| routes.base_url(id, endpoints))
            .and_then(|base| origin(&base));
        check_target(
            &parts.url,
            dev,
            route.allow_private_network,
            route_origin.as_deref(),
        )?;
        if credential == RouteCredential::Session
            && (origin(&parts.url) != initial_origin
                || !routes.session_allowed(&parts.url, endpoints))
        {
            return Err(denied(format!(
                "the session credential is not sent to {}",
                origin(&parts.url).unwrap_or_default()
            )));
        }
        if credential == RouteCredential::Session {
            parts.headers.retain(|name, _| !protected_header(name));
        }
        let credentials = self
            .credentials(
                namespace.as_deref(),
                credential,
                registered.as_deref(),
                &parts.url,
                lease,
            )
            .await?;
        let exchange = Exchange {
            routes,
            endpoints,
            dev,
            route: &route,
            credential,
            credentials,
            lease,
            credential_origin: origin(&parts.url),
            route_origin,
            timeout: std::time::Duration::from_millis(
                request
                    .timeout_ms
                    .or(route.timeout_ms)
                    .unwrap_or(super::HTTP_REQUEST_TIMEOUT.as_millis() as u64),
            ),
        };
        let result = self.send(parts, &exchange, &transfer).await;
        if let Some(lease) = lease {
            lease.ensure_current().await?;
        }
        result
    }

    /// The injected headers for the target origin; computed after the interceptors ran.
    async fn credentials(
        &self,
        namespace: Option<&str>,
        credential: RouteCredential,
        registered: Option<&RegisteredRoute>,
        url: &str,
        lease: Option<&ServiceCredentialLease>,
    ) -> Result<HashMap<String, String>> {
        let mut headers = HashMap::new();
        match credential {
            RouteCredential::None | RouteCredential::Session => {}
            RouteCredential::Delegated | RouteCredential::Host => {
                let (Some(namespace), Some(tokens)) =
                    (namespace, registered.and_then(|r| r.tokens.clone()))
                else {
                    return Err(unauthenticated("the route has no token provider".into()));
                };
                let audience = origin(url).unwrap_or_default();
                let token = tokens
                    .token(
                        namespace,
                        &audience,
                        lease.map(ServiceCredentialLease::owner),
                    )
                    .await
                    .map_err(|_| unauthenticated("the route could not obtain a token".into()))?;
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
            for (name, value) in exchange.credentials_for(&parts.url).await? {
                builder = builder.header(name, value);
            }
            let response = builder.send().await.map_err(|error| {
                if error.is_connect() || super::router::is_tls_failure(&error) {
                    CoreSdkError::localized(
                        ErrorCode::NetworkUnreachable,
                        "could not connect to the HTTP origin",
                    )
                } else {
                    CoreSdkError::localized(
                        ErrorCode::NetworkUncertain,
                        "the HTTP response was lost",
                    )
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
                if origin(&next) != origin(&parts.url) {
                    if !matches!(parts.method.as_str(), "GET" | "HEAD") {
                        return Err(denied(
                            "HTTP writes cannot redirect to a different origin".into(),
                        ));
                    }
                    parts.headers.retain(|name, _| !protected_header(name));
                }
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
            let body = if let Some(destination) = &transfer.download_to {
                super::service_download::receive(
                    self.tasks,
                    response,
                    destination.clone(),
                    transfer.on_download.clone(),
                    exchange.lease.cloned(),
                )
                .await?;
                Vec::new()
            } else {
                receive_bytes(response, transfer).await?
            };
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
        headers.extend(exchange.credentials_for(&parts.url).await?);
        let (status, headers, body) = super::http_client_wasm::fetch_raw(
            self.transport.local_tasks(),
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
    endpoints: Option<&'a CoreEndpoints>,
    dev: bool,
    route: &'a ServiceRoute,
    credential: RouteCredential,
    credentials: HashMap<String, String>,
    lease: Option<&'a ServiceCredentialLease>,
    /// The origin the credentials were issued for.
    credential_origin: Option<String>,
    route_origin: Option<String>,
    timeout: std::time::Duration,
}

impl Exchange<'_> {
    /// Credentials for one hop, judged again by that hop's origin.
    async fn credentials_for(&self, url: &str) -> Result<HashMap<String, String>> {
        let same_origin =
            origin(url).is_some_and(|origin| Some(&origin) == self.credential_origin.as_ref());
        if let Some(lease) = self.lease {
            let snapshot = lease.credentials().await?;
            if same_origin && self.credential == RouteCredential::Session {
                if !self.routes.session_allowed(url, self.endpoints) {
                    return Err(denied(
                        "the request origin no longer trusts the session".into(),
                    ));
                }
                return Ok(HashMap::from([
                    (
                        "authorization".into(),
                        format!("Bearer {}", snapshot.bearer),
                    ),
                    ("x-user-id".into(), snapshot.owner.user_id),
                    ("x-app-id".into(), snapshot.owner.app_id),
                    ("x-session-id".into(), snapshot.session_id),
                ]));
            }
        }
        Ok(if same_origin {
            self.credentials.clone()
        } else {
            HashMap::new()
        })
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

fn protected_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization")
        || IDENTITY_HEADERS
            .iter()
            .any(|header| name.eq_ignore_ascii_case(header))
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
    // passes. Upgrade to a resolver-level check if routes ever take app-supplied hosts.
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

#[cfg(not(target_arch = "wasm32"))]
async fn receive_bytes(response: reqwest::Response, transfer: &ServiceTransfer) -> Result<Vec<u8>> {
    use futures_util::StreamExt as _;

    let Some(report) = &transfer.on_download else {
        return Ok(response
            .bytes()
            .await
            .map_err(super::http_client::send_failure)?
            .to_vec());
    };
    let total = response.content_length();
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.map_err(super::http_client::send_failure)?);
        report(crate::domain::FileDownloadProgress {
            downloaded: u64::try_from(body.len()).unwrap_or(u64::MAX),
            total,
        });
    }
    Ok(body)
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

#[async_trait::async_trait]
impl ServiceHttpPort for ServiceHttpAdapter {
    /// A handle limited to the route of `namespace`.
    fn bound_to(
        &self,
        namespace: &str,
        session: Arc<dyn SessionScope>,
    ) -> Arc<dyn ServiceHttpPort> {
        Arc::new(Self {
            bound: Some(namespace.to_owned()),
            session: Some(session),
            ..self.clone()
        })
    }

    fn ensure_current(&self) -> Result<()> {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.is_ended())
        {
            return Err(Self::retired_account());
        }
        Ok(())
    }

    /// The namespace this handle is bound to; `None` for the host handle.
    fn namespace(&self) -> Option<&str> {
        self.bound.as_deref()
    }

    /// The base URL route `id` resolves to now: its registered base, else
    /// `endpoints.serviceBaseUrls[id]`. Missing → `ConfigurationError`.
    fn route_base(&self, id: &str) -> Result<String> {
        self.ensure_current()?;
        self.may_use(id)?;
        let snapshot = self.connection.endpoint_snapshot().ok();
        self.routes
            .base_url(id, snapshot.as_ref().map(|snapshot| &snapshot.endpoints))
            .ok_or_else(|| config_error(format!("service route {id} has no address")))
    }

    /// Register or replace the route of `namespace`. Host code only.
    fn register_route(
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
    fn unregister_route(&self, namespace: &str) -> Result<bool> {
        self.host_only()?;
        self.router(namespace).unregister_route(namespace)
    }

    /// Add an interceptor for route `scope` or `"*"` (every request). Host code only.
    fn add_interceptor(&self, scope: &str, interceptor: Arc<dyn HttpInterceptor>) -> Result<()> {
        self.host_only()?;
        if scope != "*" && !crate::domain::config::is_route_id(scope) {
            return Err(config_error(format!("invalid interceptor scope: {scope}")));
        }
        self.routes.add_interceptor(scope.to_owned(), interceptor);
        Ok(())
    }

    /// Whether a request finally sent to `url` may carry the session bearer.
    fn session_allowed(&self, url: &str) -> bool {
        if self.ensure_current().is_err() {
            return false;
        }
        let snapshot = self.connection.endpoint_snapshot().ok();
        self.routes
            .session_allowed(url, snapshot.as_ref().map(|snapshot| &snapshot.endpoints))
    }

    fn credential_for(&self, request: &ServiceRequest) -> Result<RouteCredential> {
        self.ensure_current()?;
        let snapshot = self.connection.endpoint_snapshot().ok();
        let namespace = self.request_route(
            request,
            snapshot.as_ref().map(|snapshot| &snapshot.endpoints),
        )?;
        Ok(request.credential.unwrap_or_else(|| {
            namespace
                .as_deref()
                .and_then(|id| self.routes.get(id))
                .map_or(RouteCredential::None, |registered| {
                    registered.route.credential
                })
        }))
    }

    /// A request with a streamed or multipart body, progress, a download target and a
    /// cancel id. Interceptors see `body: None` for a streamed body (its `Content-Type` is set).
    async fn request_with(
        &self,
        request: ServiceRequest,
        transfer: ServiceTransfer,
        lease: Option<&ServiceCredentialLease>,
    ) -> Result<HttpResponseParts> {
        let exchange = async {
            let Some(id) = transfer.transfer_id.clone() else {
                return self.exchange(request, transfer, lease).await;
            };
            let (handle, registration) = futures::future::AbortHandle::new_pair();
            let _active = self
                .routes
                .transfers
                .admit(self.bound.as_deref(), &id, handle)?;
            futures::future::Abortable::new(self.exchange(request, transfer, lease), registration)
                .await
                .unwrap_or_else(|_| Err(cancelled()))
        };
        let Some(session) = &self.session else {
            return exchange.await;
        };
        tokio::select! {
            biased;
            () = session.ended() => Err(Self::retired_account()),
            result = exchange => {
                self.ensure_current()?;
                result
            }
        }
    }

    /// Stop the transfer started with `transfer_id` on this handle; false when none runs.
    fn cancel_transfer(&self, transfer_id: &str) -> bool {
        self.ensure_current().is_ok()
            && self
                .routes
                .transfers
                .cancel(self.bound.as_deref(), transfer_id)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/service_http_tests.rs"]
mod tests;
