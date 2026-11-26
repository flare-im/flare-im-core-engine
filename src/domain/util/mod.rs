//! 领域层可用的纯工具：ID、时间、日期换算、JSON 读取、常量、租户与命名空间规则。

pub mod constants;
pub mod date;
pub mod id;
pub mod json;
pub mod time;

pub const DEFAULT_TENANT_ID: &str = "0";

#[inline]
pub fn normalize_tenant_id(tenant_id: impl AsRef<str>) -> String {
    match tenant_id.as_ref().trim() {
        "" | "default" => DEFAULT_TENANT_ID.to_string(),
        tenant_id => tenant_id.to_string(),
    }
}

pub use constants::{
    RELIABLE_QUEUE_MAX_IN_FLIGHT, RELIABLE_QUEUE_MAX_RETRIES, RELIABLE_QUEUE_TIMEOUT_SECS,
    REQUEST_TIMEOUT_SECS, WAIT_ACK_TIMEOUT_SECS,
};
pub use date::{
    ms_to_prost_timestamp, ms_to_rfc3339, prost_timestamp_to_ms, prost_timestamp_to_rfc3339,
    prost_timestamp_to_rfc3339_parts, rfc3339_to_prost_timestamp, system_time_to_prost_timestamp,
};
pub use time::{
    TimeoutElapsed, deadline_after, delay, is_deadline_elapsed, now_millis, timeout,
    yield_for_frame,
};

/// Whether `name` is under the dotted `namespace` (`ns.x`, `ns.x.y`), never
/// `namespace` itself or a sibling that only starts with the same letters.
/// The same as `name.starts_with(&format!("{namespace}."))`, without the
/// text it builds.
pub fn is_under_namespace(name: &str, namespace: &str) -> bool {
    name.strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with('.'))
}
