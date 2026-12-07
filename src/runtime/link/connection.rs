//! Device-local state shared by Core HTTP and the session transport.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flare_im_core_protocol_grpc_access::network::NetPrint;

use crate::domain::config::port::ServiceHttp;
use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::domain::link::{model::EndpointSnapshot, port::LinkEndpoints};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::transport::http::HttpClient;
use crate::infrastructure::transport::http::router::{CoreHttpService, HttpRouter};
use crate::infrastructure::transport::http::service_http::{ServiceHttpAdapter, ServiceRoutes};
use crate::runtime::link::endpoint_store::EndpointStore;

use super::heartbeat_learning::HeartbeatLearning;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ProtocolMode {
    #[default]
    Race,
    WebSocket,
    Quic,
}

#[derive(Default)]
struct Network {
    fingerprint: NetPrint,
    unavailable: bool,
}

#[derive(Default)]
pub(crate) struct ConnectionRuntime {
    pub endpoints: Option<EndpointStore>,
    pub heartbeat_learning: HeartbeatLearning,
    /// Namespace HTTP routes registered by host code; live for this initialized client.
    pub service_routes: Arc<ServiceRoutes>,
    network: Mutex<Network>,
    protocol_mode: Mutex<ProtocolMode>,
    allow_cleartext: bool,
}

impl LinkEndpoints for ConnectionRuntime {
    fn endpoint_snapshot(&self) -> Result<Arc<EndpointSnapshot>> {
        Ok(self.endpoint_store()?.snapshot())
    }

    fn deployment_identity(&self) -> &str {
        self.endpoints
            .as_ref()
            .map_or("", |store| store.deployment.as_str())
    }

    fn network_unavailable(&self) -> bool {
        ConnectionRuntime::network_unavailable(self)
    }

    fn development_mode(&self) -> bool {
        ConnectionRuntime::development_mode(self)
    }
}

impl ConnectionRuntime {
    pub(crate) fn http_router(self: &Arc<Self>, service: CoreHttpService) -> HttpRouter {
        HttpRouter::new(self.clone(), self.service_routes.clone(), service)
    }

    pub(crate) fn service_http(self: &Arc<Self>, transport: &HttpClient) -> ServiceHttp {
        ServiceHttp::new(ServiceHttpAdapter::new(
            self.clone(),
            self.service_routes.clone(),
            transport,
            #[cfg(not(target_arch = "wasm32"))]
            &crate::runtime::executor::PlatformTasks,
        ))
    }

    pub fn new(endpoints: Option<CoreEndpoints>, allow_cleartext: bool) -> Self {
        Self {
            endpoints: endpoints.map(|endpoints| EndpointStore::new(endpoints, allow_cleartext)),
            allow_cleartext,
            ..Self::default()
        }
    }

    pub fn endpoint_revision(&self) -> Option<u32> {
        self.endpoints
            .as_ref()
            .map(|store| store.snapshot().revision)
    }

    pub fn development_mode(&self) -> bool {
        self.allow_cleartext
    }

    pub fn endpoint_store(&self) -> Result<&EndpointStore> {
        self.endpoints.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "initialise Core with sdkConfig.endpoints",
            )
        })
    }

    pub fn validate_replacement(&self, endpoints: CoreEndpoints) -> Result<CoreEndpoints> {
        endpoints.validate(self.endpoint_store()?.allow_cleartext)
    }

    pub fn replace_endpoints(&self, endpoints: CoreEndpoints) -> Result<EndpointUpdate> {
        self.endpoint_store()?.replace(endpoints)
    }

    pub fn report_network(
        &self,
        available: bool,
        interface: Option<&str>,
        hint: Option<&str>,
    ) -> bool {
        let fingerprint = NetPrint::from_parts(interface, hint);
        let mut network = lock(&self.network);
        network.unavailable = !available;
        let changed = network.fingerprint != fingerprint;
        network.fingerprint = fingerprint;
        changed
    }

    pub fn network_unavailable(&self) -> bool {
        lock(&self.network).unavailable
    }

    pub fn net(&self) -> NetPrint {
        lock(&self.network).fingerprint
    }

    pub fn set_protocol_mode(&self, mode: ProtocolMode) -> bool {
        std::mem::replace(&mut *lock(&self.protocol_mode), mode) != mode
    }

    pub fn protocol_mode(&self) -> ProtocolMode {
        *lock(&self.protocol_mode)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn now_ms() -> i64 {
    crate::runtime::executor::now_millis() as i64
}
