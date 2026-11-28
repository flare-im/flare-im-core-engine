//! 全局常量 — 超时、重试等，保证「可靠队列 + 状态机」行为一致。

/// 单次请求/发送超时（秒）
pub const REQUEST_TIMEOUT_SECS: u64 = 15;
/// 等待 SendAck 超时（秒，可靠队列入队后）
pub const WAIT_ACK_TIMEOUT_SECS: u64 = 30;
/// 可靠队列单条消息超时（秒）
pub const RELIABLE_QUEUE_TIMEOUT_SECS: u64 = 120;
/// 可靠队列最大重试次数
pub const RELIABLE_QUEUE_MAX_RETRIES: u32 = 3;
/// 可靠队列最大在途消息数；有界流水线，避免单 ACK 串行成为端到端瓶颈。
pub const RELIABLE_QUEUE_MAX_IN_FLIGHT: usize = 32;

pub const DEFAULT_TENANT_ID: &str = "0";

#[inline]
pub fn normalize_tenant_id(tenant_id: impl AsRef<str>) -> String {
    match tenant_id.as_ref().trim() {
        "" | "default" => DEFAULT_TENANT_ID.to_string(),
        tenant_id => tenant_id.to_string(),
    }
}

/// Whether `name` is under the dotted `namespace` (`ns.x`, `ns.x.y`), never
/// `namespace` itself or a sibling that only starts with the same letters.
/// The same as `name.starts_with(&format!("{namespace}."))`, without the
/// text it builds.
pub fn is_under_namespace(name: &str, namespace: &str) -> bool {
    name.strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with('.'))
}
