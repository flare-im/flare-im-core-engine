//! 宿主提供直连地址，连接状态机处理建连和重连。

use std::sync::Arc;
use std::time::Duration;

use crate::domain::config::port::ServiceHttp;
use crate::infrastructure::transport::http::{
    HttpClient, HttpRequestContext, router::CoreHttpService,
};
use crate::runtime::link::ProtocolMode;

use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::domain::link::model::{
    LinkPolicy, ReachDiagnosis, ReachDiagnosisInput, ReachDiagnosisOutcome, ReachDiagnosisRequest,
    ReachFacts, ReachInput, ReachPlan, ReachPush, WakeResult,
};
use crate::domain::link::policy::reach_diagnosis;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::ConnectionStatus;
use crate::runtime::link::{ConnectionRuntime, ReachProfile};

use super::ClientRuntime;

/// 报告的上限；超过时只留检查清单（实际约 1 KiB）。
const REACH_REPORT_MAX_BYTES: usize = 4096;

/// 触达诊断的导出报告（`flare.reach-diagnosis/v1`），用户会转给客服甚至第三方，所以按字段白名单出：
/// 只有枚举、布尔、计数、毫秒时间戳和推送渠道名；不放用户、设备、应用 id，令牌，接入地址，会话或
/// 消息内容，错误原文。
struct ReachReport<'a> {
    platform: &'a str,
    reach: &'a ReachInput,
    push: &'a ReachPush,
    push_state: &'a str,
    request: &'a ReachDiagnosisRequest,
    outcome: &'a ReachDiagnosisOutcome,
    stats: (Option<u64>, Option<u64>, u32),
    now_ms: u64,
}

impl ReachReport<'_> {
    fn render(&self) -> String {
        use serde_json::json;
        let outcome = self.outcome;
        let reach = self.reach;
        let report = json!({
            "schema": "flare.reach-diagnosis/v1",
            "generatedAtMs": self.now_ms,
            "platform": self.platform,
            "engineVersion": env!("CARGO_PKG_VERSION"),
            "level": outcome.plan.level,
            "mode": outcome.mode,
            "status": outcome.status,
            "checks": outcome.checks,
            "plan": outcome.plan,
            "facts": {
                "residentSwitch": reach.resident_switch,
                "residentRunning": reach.resident_running,
                "powerSaver": reach.power_saver,
                "allowResidentLink": reach.allow_resident_link,
                "notifications": reach.notifications,
            },
            "push": {
                "state": self.push_state,
                "bindings": self.push.bindings.iter().map(|(provider, deliverable)| {
                    json!({ "provider": provider, "deliverable": deliverable })
                }).collect::<Vec<_>>(),
            },
            "platformFacts": self.request,
            "stats": {
                "lastAlertAtMs": self.stats.0,
                "lastRemotePushAtMs": self.stats.1,
                "catchUpAlerts": self.stats.2,
            },
        })
        .to_string();
        if report.len() <= REACH_REPORT_MAX_BYTES {
            return report;
        }
        json!({ "schema": "flare.reach-diagnosis/v1", "checks": outcome.checks }).to_string()
    }
}

/// Owned inputs captured together before building the HTTP transport.
pub(super) struct ServiceHttpSnapshot {
    connection: Arc<ConnectionRuntime>,
    context: Arc<HttpRequestContext>,
    #[cfg(not(target_arch = "wasm32"))]
    config: crate::runtime::assembler::device_config::SdkConfig,
}

impl ServiceHttpSnapshot {
    pub(super) fn capture(state: &super::IMClientInner) -> Result<Self> {
        Ok(Self {
            connection: state
                .connection
                .clone()
                .ok_or_else(ClientRuntime::uninitialised_connection)?,
            context: state
                .http_request_context
                .clone()
                .ok_or_else(ClientRuntime::uninitialised_connection)?,
            #[cfg(not(target_arch = "wasm32"))]
            config: crate::runtime::assembler::account_config::merge_sdk_config_onto(
                state.configured_config.clone().unwrap_or_default(),
                state.sdk_config.as_ref(),
            ),
        })
    }

    pub(super) fn into_http(self) -> ServiceHttp {
        self.connection.service_http(&self.transport())
    }

    fn transport(&self) -> HttpClient {
        let router = self.connection.http_router(CoreHttpService::CoreApi);
        #[cfg(not(target_arch = "wasm32"))]
        return HttpClient::routed(router, self.context.clone(), self.config.core_tls_config());
        #[cfg(target_arch = "wasm32")]
        HttpClient::routed(router, self.context.clone())
    }
}

impl ClientRuntime {
    /// Replace the complete host-selected address group for this Core deployment.
    pub(crate) async fn replace_link_endpoints(
        &self,
        endpoints: CoreEndpoints,
    ) -> Result<EndpointUpdate> {
        let g = self.device.inner.read().await;
        let runtime = g
            .connection
            .as_ref()
            .ok_or_else(Self::uninitialised_connection)?;
        let endpoints = runtime.validate_replacement(endpoints)?;
        if let Some(link) = g.engine.as_ref().map(|engine| engine.link())
            && Arc::ptr_eq(runtime, link.connection())
        {
            return link.replace_endpoints(endpoints).await;
        }
        runtime.replace_endpoints(endpoints)
    }

    /// 状态机与这里共用同一份 [`ConnectionRuntime`]，每次建连时读策略，所以不用经命令通道。
    /// 允不允许常驻即时进触达计划。
    pub(crate) async fn set_link_policy(&self, policy: LinkPolicy) -> Result<()> {
        self.device
            .inner
            .read()
            .await
            .connection
            .as_ref()
            .ok_or_else(Self::uninitialised_connection)?
            .set_link_policy(policy)?;
        self.device
            .reach_facts
            .set_allow_resident_link(policy.allow_resident_link);
        Ok(())
    }

    /// 平台报触达事实（`lifecycle.report_reach_facts`），答复此刻的触达计划。不联网，登录前也能调
    /// （那时推送一律不可用）。
    pub(crate) fn report_reach_facts(&self, facts: ReachFacts) -> ReachPlan {
        self.refresh_push_reach();
        self.device.reach_facts.report(facts);
        self.device.reach_facts.plan(ReachProfile::for_platform(
            crate::runtime::assembler::connect_platform().as_str(),
        ))
    }

    /// 触达诊断（`diagnostics.reach`）：先刷新推送事实，再把触达事实、推送绑定、链路阶段与平台带来的
    /// 事实交给纯函数判定，最后组报告。只读内存，不联网，登录前也能调。
    pub(crate) async fn diagnose_reach(&self, request: ReachDiagnosisRequest) -> ReachDiagnosis {
        self.refresh_push_reach();
        let platform = crate::runtime::assembler::connect_platform();
        let reach = self
            .device
            .reach_facts
            .input(ReachProfile::for_platform(&platform));
        let push = self.device.push_lifecycle.diagnosis();
        let link = self.link_status().await.phase;
        let now_ms = crate::runtime::executor::now_millis();
        let outcome = reach_diagnosis(&ReachDiagnosisInput {
            reach,
            push: &push,
            request: &request,
            link,
            now_ms,
        });
        let stats = self.device.notification_host.alert_stats();
        let report = ReachReport {
            platform: &platform,
            reach: &reach,
            push: &push,
            push_state: &self.device.push_lifecycle.status().state,
            request: &request,
            outcome: &outcome,
            stats,
            now_ms,
        }
        .render();
        ReachDiagnosis {
            status: outcome.status,
            level: outcome.plan.level,
            checks: outcome.checks,
            last_alert_at_ms: stats.0,
            last_remote_push_at_ms: stats.1,
            catch_up_alerts: stats.2,
            report,
        }
    }

    pub(crate) async fn connection_runtime(&self) -> Option<Arc<ConnectionRuntime>> {
        self.device.inner.read().await.connection.clone()
    }

    /// 当前连接状态（`connection://status` 的最新值）。没有会话时为 `idle`。
    pub(crate) async fn link_status(&self) -> ConnectionStatus {
        let g = self.device.inner.read().await;
        let access = g.connection.as_ref();
        match g.engine.as_ref().filter(|engine| {
            access.is_none_or(|runtime| {
                runtime.endpoints.is_none() || Arc::ptr_eq(runtime, engine.link().connection())
            })
        }) {
            Some(engine) => engine.connection_status(),
            None => {
                let mut status =
                    ConnectionStatus::idle(access.is_some_and(|access| access.development_mode()));
                status.endpoint_revision = access.and_then(|access| access.endpoint_revision());
                status
            }
        }
    }

    /// Most recent outbound session traffic. Zero means no packet has been sent.
    pub(crate) async fn link_last_outbound_activity(&self) -> u64 {
        self.device
            .inner
            .read()
            .await
            .engine
            .as_ref()
            .map_or(0, |engine| engine.sender().last_activity_ms())
    }

    /// 平台闹钟唤醒（`lifecycle.wake`）。还没有会话时立即答复：不在线，也不用再叫醒。
    pub(crate) async fn wake_link(&self, budget_ms: u32) -> WakeResult {
        let link = self
            .device
            .inner
            .read()
            .await
            .engine
            .as_ref()
            .map(|engine| engine.link().clone());
        match link {
            Some(link) => {
                link.alarm_wake(Duration::from_millis(u64::from(budget_ms)))
                    .await
            }
            None => WakeResult::default(),
        }
    }

    /// 横幅「立即重试」：重置退避，立即一轮。在线、正在连接或已终止时不打断。
    pub(crate) async fn retry_link(&self, generation: u64) -> Result<()> {
        let link = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return Err(Self::not_connected());
            }
            g.engine.as_ref().map(|engine| engine.link().clone())
        };
        let link = link.ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::NotConnected, "no session to reconnect")
        })?;
        self.in_session_generation(generation, async {
            link.reconnect_now().await;
            Ok(())
        })
        .await
    }

    /// Applies a host-selected IM transport policy without replacing the session.
    pub(crate) async fn set_link_protocol(&self, mode: &str) -> Result<()> {
        let mode = match mode {
            "race" => ProtocolMode::Race,
            "ws" => ProtocolMode::WebSocket,
            "quic" if cfg!(all(feature = "quic", not(target_arch = "wasm32"))) => {
                ProtocolMode::Quic
            }
            "quic" => {
                return Err(CoreSdkError::localized(
                    ErrorCode::OperationNotSupported,
                    "QUIC is unavailable in this build",
                ));
            }
            _ => {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "protocol mode must be ws, quic, or race",
                ));
            }
        };
        let link = {
            let g = self.device.inner.read().await;
            let access = g
                .connection
                .as_ref()
                .ok_or_else(Self::uninitialised_connection)?;
            if mode == ProtocolMode::Quic
                && access
                    .endpoints
                    .as_ref()
                    .is_some_and(|store| store.snapshot().endpoints.quic_url.is_none())
            {
                return Err(CoreSdkError::localized(
                    ErrorCode::ConfigurationError,
                    "QUIC requires sdkConfig.endpoints.quicUrl",
                ));
            }
            let changed = access.set_protocol_mode(mode);
            g.engine
                .as_ref()
                .map(|engine| engine.link())
                .filter(|link| {
                    if Arc::ptr_eq(access, link.connection()) {
                        changed
                    } else {
                        link.connection().set_protocol_mode(mode)
                    }
                })
                .cloned()
        };
        if let Some(link) = link {
            link.protocol_mode_changed().await;
        }
        Ok(())
    }

    pub(crate) async fn http_client(
        &self,
        service: crate::infrastructure::transport::http::router::CoreHttpService,
    ) -> Result<crate::infrastructure::transport::http::HttpClient> {
        use crate::infrastructure::transport::http::HttpClient;

        use crate::runtime::assembler::account_config::merge_sdk_config_onto;

        let access = self.require_connection().await?;
        let (context, config) = {
            let g = self.device.inner.read().await;
            let base = g.configured_config.clone().unwrap_or_default();
            (
                g.http_request_context.clone(),
                merge_sdk_config_onto(base, g.sdk_config.as_ref()),
            )
        };
        let context = context.ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "the HTTP context is not initialised; call init first",
            )
        })?;
        let core_api =
            service == crate::infrastructure::transport::http::router::CoreHttpService::CoreApi;
        let router = access.http_router(service);
        #[cfg(not(target_arch = "wasm32"))]
        let http = HttpClient::routed(router, context, config.core_tls_config());
        #[cfg(target_arch = "wasm32")]
        let http = {
            let _ = &config;
            HttpClient::routed(router, context)
        };
        Ok(if core_api {
            http.with_core_bearer()
        } else {
            http.anonymous_clone()
        })
    }

    /// Generic HTTP over namespace service routes (host handle: may register routes and interceptors).
    pub async fn service_http(&self) -> Result<ServiceHttp> {
        let snapshot = {
            let state = self.device.inner.read().await;
            ServiceHttpSnapshot::capture(&state)?
        };
        Ok(snapshot.into_http())
    }

    pub(crate) fn service_http_snapshot(&self) -> Result<ServiceHttp> {
        let snapshot = {
            let state = self.read_inner()?;
            ServiceHttpSnapshot::capture(&state)?
        };
        Ok(snapshot.into_http())
    }

    pub(crate) fn set_plugin_file_route(&self, http: ServiceHttp, id: &str) -> Result<()> {
        let (host, snapshot) = {
            let state = self.read_inner()?;
            (
                state.plugin_host.clone(),
                ServiceHttpSnapshot::capture(&state)?,
            )
        };
        host.set_file_route(snapshot.transport(), http, id);
        Ok(())
    }

    fn uninitialised_connection() -> CoreSdkError {
        CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            "connection is not initialised; call init with sdkConfig.endpoints",
        )
    }

    async fn require_connection(&self) -> Result<Arc<ConnectionRuntime>> {
        self.connection_runtime()
            .await
            .ok_or_else(Self::uninitialised_connection)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/runtime/session/client/reach_diagnosis_tests.rs"]
mod reach_diagnosis_tests;
