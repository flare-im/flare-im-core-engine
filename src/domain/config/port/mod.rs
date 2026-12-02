//! Data and port for namespace-scoped HTTP requests.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;

use crate::domain::FileDownloadProgressCallback;
use crate::domain::config::{RouteCredential, ServiceRoute};
use crate::domain::session::port::SessionScope;
use crate::error::Result;

mod credentials;
pub use credentials::{
    ServiceCredentialLease, ServiceCredentialOwner, ServiceCredentialSource, ServiceCredentials,
};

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
    /// `owner` identifies the request's session when it carries a lease.
    async fn token(
        &self,
        namespace: &str,
        audience: &str,
        owner: Option<&ServiceCredentialOwner>,
    ) -> Result<String>;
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

/// A request body that is not a plain byte buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceBody {
    /// The file at `path`, streamed (native only).
    File {
        path: PathBuf,
        content_type: Option<String>,
    },
    /// `multipart/form-data`.
    Multipart(MultipartForm),
}

/// Where a multipart part's bytes come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultipartData {
    Bytes(Vec<u8>),
    /// Streamed from disk (native only).
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartPart {
    pub name: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub data: MultipartData,
}

/// A `multipart/form-data` body: text fields and file parts, in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MultipartForm {
    pub parts: Vec<MultipartPart>,
}

impl MultipartForm {
    pub fn new() -> Self {
        Self::default()
    }

    /// A text field.
    pub fn text(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.parts.push(MultipartPart {
            name: name.into(),
            filename: None,
            content_type: None,
            data: MultipartData::Bytes(value.into().into_bytes()),
        });
        self
    }

    /// A file part from memory.
    pub fn bytes(
        mut self,
        name: impl Into<String>,
        filename: impl Into<String>,
        content_type: Option<String>,
        data: Vec<u8>,
    ) -> Self {
        self.parts.push(MultipartPart {
            name: name.into(),
            filename: Some(filename.into()),
            content_type,
            data: MultipartData::Bytes(data),
        });
        self
    }

    /// A file part streamed from `path`; the file name defaults to the path's last component.
    pub fn file(
        mut self,
        name: impl Into<String>,
        path: impl Into<PathBuf>,
        filename: Option<String>,
        content_type: Option<String>,
    ) -> Self {
        let path = path.into();
        let filename = filename.or_else(|| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
        self.parts.push(MultipartPart {
            name: name.into(),
            filename,
            content_type,
            data: MultipartData::File(path),
        });
        self
    }
}

/// What a request adds beyond [`ServiceRequest`]: a streamed body, progress,
/// a download target and a cancel id.
#[derive(Clone, Default)]
pub struct ServiceTransfer {
    /// Replaces `ServiceRequest::body`; setting both is an error.
    pub body: Option<ServiceBody>,
    /// Bytes handed to the connection so far; the total once the server answered.
    pub on_upload: Option<SentBytesCallback>,
    /// Streams the response body into this file instead of memory (native only); the
    /// response then carries an empty body.
    pub download_to: Option<PathBuf>,
    pub on_download: Option<FileDownloadProgressCallback>,
    /// Lets [`ServiceHttp::cancel_transfer`] stop this request.
    pub transfer_id: Option<String>,
}

pub type SentBytesCallback = Arc<dyn Fn(u64) + Send + Sync>;

#[async_trait]
pub(crate) trait ServiceHttpPort: Send + Sync {
    fn bound_to(&self, namespace: &str, session: Arc<dyn SessionScope>)
    -> Arc<dyn ServiceHttpPort>;
    fn ensure_current(&self) -> Result<()>;
    fn namespace(&self) -> Option<&str>;
    fn route_base(&self, id: &str) -> Result<String>;
    fn register_route(
        &self,
        namespace: &str,
        route: ServiceRoute,
        tokens: Option<Arc<dyn RouteTokenProvider>>,
    ) -> Result<()>;
    fn unregister_route(&self, namespace: &str) -> Result<bool>;
    fn add_interceptor(&self, scope: &str, interceptor: Arc<dyn HttpInterceptor>) -> Result<()>;
    fn session_allowed(&self, url: &str) -> bool;
    fn credential_for(&self, request: &ServiceRequest) -> Result<RouteCredential>;
    async fn request_with(
        &self,
        request: ServiceRequest,
        transfer: ServiceTransfer,
        lease: Option<&ServiceCredentialLease>,
    ) -> Result<HttpResponseParts>;
    fn cancel_transfer(&self, transfer_id: &str) -> bool;
}

/// Generic HTTP for a host handle or an extension's authorized namespace.
/// Transport for host-registered services. A scoped handle can use only its own route and full URLs.
#[derive(Clone)]
pub struct ServiceHttp(Arc<dyn ServiceHttpPort>);

impl ServiceHttp {
    pub(crate) fn new(port: impl ServiceHttpPort + 'static) -> Self {
        Self(Arc::new(port))
    }

    pub(crate) fn bound_to(&self, namespace: &str, session: Arc<dyn SessionScope>) -> Self {
        Self(self.0.bound_to(namespace, session))
    }

    pub(crate) fn ensure_current(&self) -> Result<()> {
        self.0.ensure_current()
    }

    /// The route namespace for an extension handle, or `None` for the host.
    pub fn namespace(&self) -> Option<&str> {
        self.0.namespace()
    }

    /// Resolve the active base URL for a route.
    pub fn route_base(&self, id: &str) -> Result<String> {
        self.0.route_base(id)
    }

    /// Register or replace a route. Available to the host.
    pub fn register_route(
        &self,
        namespace: &str,
        route: ServiceRoute,
        tokens: Option<Arc<dyn RouteTokenProvider>>,
    ) -> Result<()> {
        self.0.register_route(namespace, route, tokens)
    }

    /// Remove a route. Available to the host.
    pub fn unregister_route(&self, namespace: &str) -> Result<bool> {
        self.0.unregister_route(namespace)
    }

    /// Add an interceptor for a route or `"*"`. Available to the host.
    pub fn add_interceptor(
        &self,
        scope: &str,
        interceptor: Arc<dyn HttpInterceptor>,
    ) -> Result<()> {
        self.0.add_interceptor(scope, interceptor)
    }

    pub fn session_allowed(&self, url: &str) -> bool {
        self.0.session_allowed(url)
    }

    /// Resolves the request's credential policy without sending or reading credentials.
    pub fn credential_for(&self, request: &ServiceRequest) -> Result<RouteCredential> {
        self.0.credential_for(request)
    }

    /// Send one request without falling back to another route.
    pub async fn request(&self, request: ServiceRequest) -> Result<HttpResponseParts> {
        self.request_with(request, ServiceTransfer::default()).await
    }

    /// Send a request with an optional streamed or multipart body, progress and cancellation.
    pub async fn request_with(
        &self,
        request: ServiceRequest,
        transfer: ServiceTransfer,
    ) -> Result<HttpResponseParts> {
        self.0.request_with(request, transfer, None).await
    }

    /// Sends a request using the owner captured by the host. The lease must remain current.
    /// Session routes receive its bearer after routing and interceptors. Other policies
    /// use their own credentials while still checking the captured owner.
    /// A retry supplies the same lease so a later login cannot adopt the original request.
    pub async fn request_with_lease(
        &self,
        request: ServiceRequest,
        transfer: ServiceTransfer,
        lease: &ServiceCredentialLease,
    ) -> Result<HttpResponseParts> {
        self.0.request_with(request, transfer, Some(lease)).await
    }

    /// Cancel a running transfer on this handle.
    pub fn cancel_transfer(&self, transfer_id: &str) -> bool {
        self.0.cancel_transfer(transfer_id)
    }
}

/// Device identifier supplied by the SDK composition without coupling configuration to a platform.
pub trait DeviceIdentity: Clone + std::fmt::Debug + Send + Sync {
    type ConfiguredId;

    fn fallback_device_id() -> &'static str;
}
