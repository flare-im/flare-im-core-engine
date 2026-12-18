//! Device-local state shared by Core HTTP and the session transport.

#[cfg(any(target_arch = "wasm32", test))]
use std::sync::OnceLock;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flare_im_core_protocol::access::network::NetPrint;

use crate::domain::config::port::ServiceHttp;
use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::domain::link::model::{EndpointSnapshot, LinkPolicy};
use crate::domain::link::port::LinkEndpoints;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::transport::http::HttpClient;
use crate::infrastructure::transport::http::router::{CoreHttpService, HttpRouter};
use crate::infrastructure::transport::http::service_http::{ServiceHttpAdapter, ServiceRoutes};
use crate::runtime::assembler::device_config::SdkConfig;
use crate::runtime::link::endpoint_store::EndpointStore;

use super::heartbeat_learning::HeartbeatLearning;
use super::liveness::LinkRtt;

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
    /// 测得的往返时间：验活窗口、发送卡住起验、握手时限都按它放宽（见 `liveness`）。
    pub rtt: Arc<LinkRtt>,
    /// Namespace HTTP routes registered by host code; live for this initialized client.
    pub service_routes: Arc<ServiceRoutes>,
    #[cfg(any(target_arch = "wasm32", test))]
    storage_deployment: OnceLock<String>,
    network: Mutex<Network>,
    protocol_mode: Mutex<ProtocolMode>,
    /// 宿主给的链路参数：状态机每次发起建连时读一次，不为它重连。
    link_policy: Mutex<LinkPolicy>,
    development_environment: bool,
    endpoint_development_mode: Option<bool>,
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

    fn allows_cleartext(&self) -> bool {
        self.development_environment
    }
}

impl ConnectionRuntime {
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn web_storage_deployment(&self) -> Option<&str> {
        let initial = &self.endpoints.as_ref()?.initial.endpoints;
        Some(self.storage_deployment.get_or_init(|| {
            crate::domain::config::policy::web_storage_deployment(
                initial,
                &self.service_routes.seal_fixed_session_bases(),
            )
        }))
    }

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

    pub fn from_config(config: &SdkConfig, environment: Option<&str>) -> Result<Self> {
        let development_environment = matches!(environment, Some("development" | "dev"));
        let endpoints = config
            .endpoints
            .clone()
            .map(|value| value.validate(development_environment))
            .transpose()?;
        Ok(Self {
            endpoint_development_mode: config.endpoint_development_mode,
            ..Self::new(endpoints, development_environment)
        })
    }

    pub fn new(endpoints: Option<CoreEndpoints>, development_environment: bool) -> Self {
        Self {
            endpoints: endpoints
                .map(|endpoints| EndpointStore::new(endpoints, development_environment)),
            development_environment,
            ..Self::default()
        }
    }

    pub fn endpoint_revision(&self) -> Option<u32> {
        self.endpoints
            .as_ref()
            .map(|store| store.snapshot().revision)
    }

    pub fn development_mode(&self) -> bool {
        self.endpoints.is_some()
            && self
                .endpoint_development_mode
                .unwrap_or(self.development_environment)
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

    /// 换链路参数：下一条连接起生效。关系不成立（见 [`LinkPolicy::is_consistent`]）的拒绝。
    pub fn set_link_policy(&self, policy: LinkPolicy) -> Result<()> {
        if !policy.is_consistent() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "link policy needs timeout ≥ 2 × interval > 0 and background interval ≥ interval",
            ));
        }
        *lock(&self.link_policy) = policy;
        Ok(())
    }

    pub fn link_policy(&self) -> LinkPolicy {
        *lock(&self.link_policy)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn now_ms() -> i64 {
    crate::runtime::executor::now_millis() as i64
}
