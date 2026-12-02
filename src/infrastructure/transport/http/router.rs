//! Core HTTP address resolution and safe retries.

use std::collections::HashMap;
use std::sync::Arc;

use super::IDEMPOTENCY_KEY_HEADER;
use super::service_http::ServiceRoutes;
use crate::domain::link::port::LinkEndpoints;
use crate::error::{CoreSdkError, ErrorCode, Result};

/// 502/503/504 后重试前的退避。
pub const BAD_GATEWAY_BACKOFF_MS: u64 = 500;
/// 过载时愿意原地等的上限：服务端要求更久就直接把过载报给调用方，不让请求挂太久。
pub const MAX_OVERLOAD_WAIT_MS: u64 = 10_000;
/// 过载但没给 `Retry-After` 时的等待。
pub const DEFAULT_OVERLOAD_WAIT_MS: u64 = 1_000;

/// 请求头里是否带了幂等键（大小写不敏感）。
pub fn has_idempotency_key(headers: &HashMap<String, String>) -> bool {
    headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case(IDEMPOTENCY_KEY_HEADER) && !value.trim().is_empty()
    })
}

/// 方法对重试的安全性。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodSafety {
    /// GET / HEAD / PUT / DELETE：重复执行结果相同。
    Idempotent,
    /// 带 `Idempotency-Key` 的 POST / PATCH：服务端按键去重。
    KeyedWrite,
    /// 不带键的 POST / PATCH：重复执行可能产生两次副作用。
    UnkeyedWrite,
}

pub fn method_safety(method: &str, has_key: bool) -> MethodSafety {
    match method.to_ascii_uppercase().as_str() {
        "GET" | "HEAD" | "PUT" | "DELETE" | "OPTIONS" => MethodSafety::Idempotent,
        _ if has_key => MethodSafety::KeyedWrite,
        _ => MethodSafety::UnkeyedWrite,
    }
}

/// 一次请求失败的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpFailure {
    /// 请求没发出去（DNS、TCP）。
    ConnectPhase,
    /// 本机在拨号时报告网络已断开或没有路由。可以换入口重试，健康簿不把它当作入口故障。
    NoNetworkRoute,
    /// TLS 握手或证书校验失败（含接入点 SPKI 钉扎不符）：请求同样没发出去，健康簿记作 TLS 失败。
    Tls,
    /// 发出去了但结果没回来（读超时、连接中途被重置）。
    Uncertain,
    /// 502 / 503 / 504。
    BadGateway,
    /// 429 或服务端标明 `OVERLOADED`。
    Overloaded { retry_after_ms: Option<u64> },
}

/// 重试决定（每个请求最多重试一次；401 续期另算）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpRetry {
    /// 换一个接入点立即重试。
    AfterEndpointReplacement,
    /// 同一接入点等一会儿再试（过载：不换入口，防止级联迁移）。
    AfterOverload { delay_ms: u64 },
    /// 退避后重新选路重试。
    AfterBackoff { delay_ms: u64 },
    /// 不能重试，结果未知：返回 `NETWORK_UNCERTAIN`。
    Uncertain,
    /// 不重试，原样返回错误。
    GiveUp,
}

/// §3.9 重试表（纯函数）。
pub fn retry_decision(safety: MethodSafety, failure: HttpFailure) -> HttpRetry {
    match failure {
        HttpFailure::ConnectPhase | HttpFailure::NoNetworkRoute | HttpFailure::Tls => {
            HttpRetry::AfterEndpointReplacement
        }
        HttpFailure::Uncertain => match safety {
            MethodSafety::Idempotent | MethodSafety::KeyedWrite => {
                HttpRetry::AfterEndpointReplacement
            }
            MethodSafety::UnkeyedWrite => HttpRetry::Uncertain,
        },
        HttpFailure::BadGateway => match safety {
            MethodSafety::Idempotent | MethodSafety::KeyedWrite => HttpRetry::AfterBackoff {
                delay_ms: BAD_GATEWAY_BACKOFF_MS,
            },
            MethodSafety::UnkeyedWrite => HttpRetry::GiveUp,
        },
        // A rejection can arrive after an endpoint consumed a one-use input.
        // Without a replay guarantee, even Retry-After cannot make resending safe.
        HttpFailure::Overloaded { .. } if safety == MethodSafety::UnkeyedWrite => HttpRetry::GiveUp,
        HttpFailure::Overloaded { retry_after_ms } => {
            let wait = retry_after_ms.unwrap_or(DEFAULT_OVERLOAD_WAIT_MS);
            if wait > MAX_OVERLOAD_WAIT_MS {
                HttpRetry::GiveUp
            } else {
                HttpRetry::AfterOverload { delay_ms: wait }
            }
        }
    }
}

/// 按状态码与响应判断是否属于需要特殊处理的失败；其余状态码原样报给调用方。
pub fn classify_status(
    status: u16,
    retry_after: Option<&str>,
    machine_reason: Option<&str>,
) -> Option<HttpFailure> {
    let overloaded = status == 429 || machine_reason == Some("OVERLOADED");
    if overloaded {
        return Some(HttpFailure::Overloaded {
            retry_after_ms: retry_after.and_then(parse_retry_after_ms),
        });
    }
    matches!(status, 502..=504).then_some(HttpFailure::BadGateway)
}

/// 把过载（429 / `OVERLOADED`）交给调用方时的错误：错误码改为 `OVERLOADED`（宿主据此给出
/// OverloadedException 等类型化错误），HTTP 元数据原样保留，服务端给了等待时间就带上 `retryAfterMs`。
pub(crate) fn overloaded_error(error: CoreSdkError, retry_after_ms: Option<u64>) -> CoreSdkError {
    let error = match error {
        CoreSdkError::Localized {
            reason,
            details,
            params,
            timestamp,
            ..
        } => CoreSdkError::Localized {
            code: ErrorCode::Overloaded,
            reason,
            details,
            params,
            timestamp,
        },
        other => other,
    };
    match retry_after_ms {
        Some(retry_after_ms) => crate::error::retrying_after(error, retry_after_ms),
        None => error,
    }
}

/// `Retry-After` 只认秒数形式（HTTP 日期形式在客户端时钟不可信时没有意义）。
pub fn parse_retry_after_ms(value: &str) -> Option<u64> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .map(|seconds| seconds.saturating_mul(1_000))
}

/// 结果未知时给调用方的错误。
pub fn network_uncertain(method: &str, url: &str) -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::NetworkUncertain,
        format!(
            "{method} {url}: the request may have been processed but the response was lost; \
             it is not idempotent and was not retried"
        ),
    )
}

/// 错误链里能认出 TLS 失败的字样（rustls 的证书错误、钉扎不符、握手告警）。与传输层的分类一致：
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use flare_im_transport::cert::is_tls_failure;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn is_local_network_failure(error: &(dyn std::error::Error + 'static)) -> bool {
    use std::io::{Error, ErrorKind};

    let mut current = Some(error);
    while let Some(error) = current {
        if error.downcast_ref::<Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                ErrorKind::NetworkDown | ErrorKind::NetworkUnreachable
            )
        }) {
            return true;
        }
        current = error.source();
    }
    false
}

/// 一次请求选中的入口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub revision: u32,
    pub base: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CoreHttpService {
    CoreApi,
    Media,
    /// A service route: the registered route's base, else `endpoints.serviceBaseUrls[namespace]`.
    Namespace(String),
}

/// Core, Media and namespace routes resolve the latest address group.
#[derive(Clone)]
pub struct HttpRouter {
    connection: Arc<dyn LinkEndpoints>,
    routes: Arc<ServiceRoutes>,
    service: CoreHttpService,
}

impl HttpRouter {
    pub(crate) fn new(
        connection: Arc<dyn LinkEndpoints>,
        routes: Arc<ServiceRoutes>,
        service: CoreHttpService,
    ) -> Self {
        Self {
            connection,
            routes,
            service,
        }
    }

    /// Share the current endpoint snapshot with another Core service.
    pub(crate) fn for_service(&self, service: CoreHttpService) -> Self {
        Self {
            connection: self.connection.clone(),
            routes: self.routes.clone(),
            service,
        }
    }

    /// 稳定的部署标识（不随接入点切换变化）：本地按「哪个部署」区分持久化数据时用。
    pub fn deployment_identity(&self) -> String {
        let deployment = self.connection.deployment_identity();
        format!("direct:{deployment}:{:?}", self.service)
    }

    pub fn route(&self, exclude: &[u32], pinned: Option<u32>) -> Result<Route> {
        if self.connection.network_unavailable() {
            return Err(CoreSdkError::localized(
                ErrorCode::NetworkUnreachable,
                "the platform reports no network connection",
            ));
        }
        let snapshot = self.connection.endpoint_snapshot()?;
        let revision = snapshot.revision;
        if pinned.is_some_and(|pin| pin != revision) || exclude.contains(&revision) {
            return Err(CoreSdkError::localized(
                ErrorCode::NetworkUnreachable,
                "the requested HTTP address revision is no longer available",
            ));
        }
        let base = match &self.service {
            CoreHttpService::CoreApi => snapshot.endpoints.base_url.clone(),
            CoreHttpService::Media => snapshot
                .endpoints
                .media_base_url
                .as_ref()
                .unwrap_or(&snapshot.endpoints.base_url)
                .clone(),
            // Never falls back to the Core API: an unaddressed route is a configuration error.
            CoreHttpService::Namespace(namespace) => self
                .routes
                .base_url(namespace, Some(&snapshot.endpoints))
                .ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::ConfigurationError,
                        format!("service route {namespace} has no address"),
                    )
                })?,
        };
        Ok(Route { revision, base })
    }

    /// Register or replace the route of `namespace` (replace semantics).
    pub(crate) fn register_route(
        &self,
        namespace: &str,
        route: crate::domain::config::ServiceRoute,
        tokens: Option<Arc<dyn crate::domain::config::port::RouteTokenProvider>>,
    ) -> Result<()> {
        let route = route.validate(namespace, self.connection.development_mode())?;
        self.routes.register(namespace, route, tokens);
        Ok(())
    }

    pub(crate) fn unregister_route(&self, namespace: &str) -> bool {
        self.routes.unregister(namespace)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/router/tests.rs"]
mod tests;
