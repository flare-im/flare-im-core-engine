//! 引擎错误类型 [`CoreSdkError`] 与 `Result`；错误码 [`ErrorCode`] 沿用传输层的码表。
//!
//! 支持从 proto `RpcStatus`（code + message）映射为 `CoreSdkError`。

use std::collections::HashMap;

use flare_im_transport::common::error::TransportError;
pub use flare_im_transport::common::error::{ErrorCode, LocalizedError};
use thiserror::Error;

/// 传输层错误类型：连接、帧、编解码失败；上层各自定义 `<Ctx>Error` 并 `From<CoreSdkError>`。
#[derive(Error, Debug, Clone)]
pub enum CoreSdkError {
    /// 本地化错误（用于暴露给用户）
    #[error("错误 [{code}] {reason}", code = .code.as_str())]
    Localized {
        code: ErrorCode,
        reason: String,
        details: Option<String>,
        params: Option<HashMap<String, String>>,
        timestamp: chrono::DateTime<chrono::Utc>,
    },

    /// 系统错误（用于内部错误，不暴露给用户）
    #[error("系统错误: {0}")]
    System(String),

    /// IO 错误
    #[error("IO 错误: {0}")]
    Io(String),
}

impl CoreSdkError {
    /// 创建本地化错误
    pub fn localized(code: ErrorCode, reason: impl Into<String>) -> Self {
        CoreSdkError::Localized {
            code,
            reason: reason.into(),
            details: None,
            params: None,
            timestamp: chrono::Utc::now(),
        }
    }

    /// 创建系统错误
    pub fn system(msg: impl Into<String>) -> Self {
        CoreSdkError::System(msg.into())
    }

    /// 创建 IO 错误
    pub fn io(msg: impl Into<String>) -> Self {
        CoreSdkError::Io(msg.into())
    }

    // ============================================================
    // 便捷方法：连接相关错误
    // ============================================================

    /// 创建连接失败错误
    pub fn connection_failed(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::ConnectionFailed, reason)
    }

    /// 创建连接超时错误
    pub fn connection_timeout(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::ConnectionTimeout, reason)
    }

    /// 创建连接已关闭错误
    pub fn connection_closed(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::ConnectionClosed, reason)
    }

    // ============================================================
    // 便捷方法：认证相关错误
    // ============================================================

    /// 创建认证失败错误
    pub fn authentication_failed(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::AuthenticationFailed, reason)
    }

    /// 创建认证过期错误
    pub fn authentication_expired(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::AuthenticationExpired, reason)
    }

    // ============================================================
    // 便捷方法：协议相关错误
    // ============================================================

    /// 创建协议错误
    pub fn protocol_error(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::ProtocolError, reason)
    }

    /// 创建消息格式错误
    pub fn message_format_error(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::MessageFormatError, reason)
    }

    // ============================================================
    // 便捷方法：消息相关错误
    // ============================================================

    /// 创建消息发送失败错误
    pub fn message_send_failed(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::MessageSendFailed, reason)
    }

    // ============================================================
    // 便捷方法：用户相关错误
    // ============================================================

    /// 创建用户不存在错误
    pub fn user_not_found(user_id: impl Into<String>) -> Self {
        let mut params = HashMap::new();
        params.insert("user_id".to_string(), user_id.into());
        Self::Localized {
            code: ErrorCode::UserNotFound,
            reason: "用户不存在".to_string(),
            details: None,
            params: Some(params),
            timestamp: chrono::Utc::now(),
        }
    }

    /// 创建用户离线错误
    pub fn user_offline(user_id: impl Into<String>) -> Self {
        let mut params = HashMap::new();
        params.insert("user_id".to_string(), user_id.into());
        Self::Localized {
            code: ErrorCode::UserOffline,
            reason: "用户离线".to_string(),
            details: None,
            params: Some(params),
            timestamp: chrono::Utc::now(),
        }
    }

    // ============================================================
    // 便捷方法：序列化相关错误
    // ============================================================

    /// 创建序列化错误
    pub fn serialization_error(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::SerializationError, reason)
    }

    /// 创建反序列化错误
    pub fn deserialization_error(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::DeserializationError, reason)
    }

    /// 创建编码错误
    pub fn encoding_error(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::EncodingError, reason)
    }

    // ============================================================
    // 便捷方法：通用错误
    // ============================================================

    /// 创建通用错误
    pub fn general_error(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::GeneralError, reason)
    }

    /// 创建配置错误
    ///
    /// 用于必填配置项缺失等启动期可诊断的错误，例如未设置 `ServerEventHandler`。
    pub fn configuration_error(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::ConfigurationError, reason)
    }

    /// 创建操作超时错误
    pub fn timeout(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::OperationTimeout, reason)
    }

    /// 创建操作不支持错误
    pub fn operation_not_supported(reason: impl Into<String>) -> Self {
        Self::localized(ErrorCode::OperationNotSupported, reason)
    }

    // ============================================================
    // 信息获取方法
    // ============================================================

    /// 获取本地化错误信息（如果有）
    pub fn as_localized(&self) -> Option<LocalizedError> {
        match self {
            CoreSdkError::Localized {
                code,
                reason,
                details,
                params,
                timestamp,
            } => Some(LocalizedError {
                code: *code,
                reason: reason.clone(),
                details: details.clone(),
                params: params.clone(),
                timestamp: *timestamp,
            }),
            _ => None,
        }
    }

    /// 获取错误代码
    pub fn code(&self) -> Option<ErrorCode> {
        match self {
            CoreSdkError::Localized { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// 获取错误原因
    pub fn reason(&self) -> &str {
        match self {
            CoreSdkError::Localized { reason, .. } => reason,
            CoreSdkError::System(msg) => msg,
            CoreSdkError::Io(msg) => msg,
        }
    }

    /// 转换为本地化错误
    pub fn to_localized(self) -> LocalizedError {
        match self {
            CoreSdkError::Localized {
                code,
                reason,
                details,
                params,
                timestamp,
            } => LocalizedError {
                code,
                reason,
                details,
                params,
                timestamp,
            },
            CoreSdkError::System(msg) => LocalizedError::new(ErrorCode::InternalError, msg),
            CoreSdkError::Io(msg) => LocalizedError::new(ErrorCode::NetworkError, msg),
        }
    }

    /// 判断是否为可重试的错误
    pub fn is_retryable(&self) -> bool {
        self.code().map(|code| code.is_retryable()).unwrap_or(false)
    }
}

impl From<TransportError> for CoreSdkError {
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::Localized {
                code,
                reason,
                details,
                params,
                timestamp,
            } => Self::Localized {
                code,
                reason,
                details,
                params,
                timestamp,
            },
            TransportError::System(message) => Self::System(message),
            TransportError::Io(message) => Self::Io(message),
        }
    }
}

impl From<CoreSdkError> for TransportError {
    fn from(error: CoreSdkError) -> Self {
        match error {
            CoreSdkError::Localized {
                code,
                reason,
                details,
                params,
                timestamp,
            } => Self::Localized {
                code,
                reason,
                details,
                params,
                timestamp,
            },
            CoreSdkError::System(message) => Self::System(message),
            CoreSdkError::Io(message) => Self::Io(message),
        }
    }
}

impl From<&str> for CoreSdkError {
    fn from(error: &str) -> Self {
        Self::general_error(error)
    }
}

impl From<String> for CoreSdkError {
    fn from(error: String) -> Self {
        Self::general_error(error)
    }
}

impl From<std::io::Error> for CoreSdkError {
    fn from(error: std::io::Error) -> Self {
        Self::io(error.to_string())
    }
}

impl From<serde_json::Error> for CoreSdkError {
    fn from(error: serde_json::Error) -> Self {
        Self::deserialization_error(error.to_string())
    }
}

impl From<prost::DecodeError> for CoreSdkError {
    fn from(error: prost::DecodeError) -> Self {
        Self::deserialization_error(error.to_string())
    }
}

impl From<prost::EncodeError> for CoreSdkError {
    fn from(error: prost::EncodeError) -> Self {
        Self::encoding_error(error.to_string())
    }
}

/// 引擎结果类型。
pub type Result<T> = std::result::Result<T, CoreSdkError>;

/// Core 因租户不可用（停用、删除中）拒绝建连、踢线或拒绝请求时给出的类型化原因。
pub const TENANT_UNAVAILABLE: &str = "TENANT_UNAVAILABLE";

/// 从 proto RpcStatus 的 code + message 映射为 CoreSdkError
///
/// 与 `errors.proto` 中 ErrorCode 对齐；未命中时使用 `message` 构造 GeneralError。
///
/// # Example
///
/// ```ignore
/// return Err(from_rpc_status(rpc_status.code, rpc_status.message));
/// ```
#[inline]
pub fn from_rpc_status(code: i32, message: impl Into<String>) -> CoreSdkError {
    use flare_im_transport::common::error::ErrorCode as EC;
    let msg = message.into();
    let code = match code {
        2 => return CoreSdkError::general_error("操作已取消"),
        10 | 12 => EC::InvalidParameter,
        11 => EC::InvalidParameter,
        13 => EC::OperationNotSupported,
        20 => EC::AuthenticationFailed,
        21 => EC::PermissionDenied,
        22 | 23 => EC::TokenExpired,
        30 => EC::UserNotFound,
        31 | 32 => EC::GeneralError,
        33 | 34 => EC::ResourceExhausted,
        40 | 41 => EC::MessageRateLimitExceeded,
        42 | 43 => EC::OperationTimeout,
        50 => EC::OperationTimeout,
        51 | 52 => EC::ServiceUnavailable,
        60 => EC::InternalError,
        61 | 62 => EC::OperationNotSupported,
        _ => return CoreSdkError::localized(EC::GeneralError, msg),
    };
    CoreSdkError::localized(code, msg)
}

/// Error param naming the messages an operation refused, so a host can say which ones without
/// reading the reason text: the ids joined by `,`. The binding runtime hands it over as the typed
/// list `refusedMessageIds` (`bindings/contract/errors.json`); attach it with [`refusing_messages`],
/// read it with [`refused_message_ids`].
pub const REFUSED_MESSAGE_IDS: &str = "refusedMessageIds";

/// Most ids one error names. Enough for any selection a person makes, and it bounds what an error
/// carries across a binding (at most about 64 KiB).
pub const MAX_REFUSED_MESSAGE_IDS: usize = 500;

/// Longest id an error names, in bytes.
pub const MAX_REFUSED_MESSAGE_ID_BYTES: usize = 128;

/// A message id as an error may name it: 1 to [`MAX_REFUSED_MESSAGE_ID_BYTES`] bytes of ASCII
/// letters, digits, `.`, `_`, `:` or `-` (server ids and client message ids alike), so it can
/// never split, smuggle markup or run long.
fn is_namable_message_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_REFUSED_MESSAGE_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// `error` naming the messages it refused ([`REFUSED_MESSAGE_IDS`]): in order, each once.
///
/// Names none unless there are 1 to [`MAX_REFUSED_MESSAGE_IDS`] ids and every one is well formed:
/// part of the list would misstate how many were refused. Only a localized error carries params.
pub fn refusing_messages<I, S>(error: CoreSdkError, ids: I) -> CoreSdkError
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut named: Vec<String> = Vec::new();
    for id in ids {
        let id = id.as_ref();
        if !is_namable_message_id(id) {
            return error;
        }
        if !named.iter().any(|seen| seen == id) {
            named.push(id.to_owned());
        }
    }
    if named.is_empty() || named.len() > MAX_REFUSED_MESSAGE_IDS {
        return error;
    }
    match error {
        CoreSdkError::Localized {
            code,
            reason,
            details,
            params,
            timestamp,
        } => {
            let mut params = params.unwrap_or_default();
            params.insert(REFUSED_MESSAGE_IDS.to_owned(), named.join(","));
            CoreSdkError::Localized {
                code,
                reason,
                details,
                params: Some(params),
                timestamp,
            }
        }
        other => other,
    }
}

/// The messages `error` refused, as [`refusing_messages`] named them; `None` when it names none,
/// more than [`MAX_REFUSED_MESSAGE_IDS`], or any id that is not well formed.
pub fn refused_message_ids(error: &CoreSdkError) -> Option<Vec<String>> {
    let CoreSdkError::Localized {
        params: Some(params),
        ..
    } = error
    else {
        return None;
    };
    let ids: Vec<String> = params
        .get(REFUSED_MESSAGE_IDS)?
        .split(',')
        .map(str::to_owned)
        .collect();
    (ids.len() <= MAX_REFUSED_MESSAGE_IDS && ids.iter().all(|id| is_namable_message_id(id)))
        .then_some(ids)
}

/// Error param carrying how long the server asked to wait before retrying, in milliseconds
/// (`OVERLOADED`: the IM gateway's `retry_after_ms`, an HTTP `Retry-After`). The binding runtime
/// hands it over as the number `retryAfterMs` (`bindings/contract/errors.json`); attach it with
/// [`retrying_after`], read it with [`retry_after_ms`].
pub const RETRY_AFTER_MS: &str = "retryAfterMs";

/// Longest wait an error passes on: a day. A server asking for more is clamped, so the value stays
/// exact in a JavaScript number and a host never schedules something absurd.
pub const MAX_RETRY_AFTER_MS: u64 = 24 * 60 * 60 * 1_000;

/// `error` carrying the server's retry wait ([`RETRY_AFTER_MS`]), clamped to
/// [`MAX_RETRY_AFTER_MS`]. Only a localized error carries params.
pub fn retrying_after(error: CoreSdkError, retry_after_ms: u64) -> CoreSdkError {
    match error {
        CoreSdkError::Localized {
            code,
            reason,
            details,
            params,
            timestamp,
        } => {
            let mut params = params.unwrap_or_default();
            params.insert(
                RETRY_AFTER_MS.to_owned(),
                retry_after_ms.min(MAX_RETRY_AFTER_MS).to_string(),
            );
            CoreSdkError::Localized {
                code,
                reason,
                details,
                params: Some(params),
                timestamp,
            }
        }
        other => other,
    }
}

/// The server's retry wait `error` carries ([`retrying_after`]); `None` when it carries none.
pub fn retry_after_ms(error: &CoreSdkError) -> Option<u64> {
    let CoreSdkError::Localized {
        params: Some(params),
        ..
    } = error
    else {
        return None;
    };
    params
        .get(RETRY_AFTER_MS)?
        .parse::<u64>()
        .ok()
        .map(|ms| ms.min(MAX_RETRY_AFTER_MS))
}

/// 建连失败里链路自己会恢复的那些：链路状态机保留会话、按退避重试，所以 `login` / `connect` 遇到它们
/// 照常成功，在不在线只由 `connection://status` 表达（waitingForNetwork / reconnecting）。
///
/// 没网、连不上（各类连接与网络错误，链路统一归为 `CONNECTION_FAILED`）、握手超时、服务端限流、服务暂不
/// 可用（含接入清单、令牌暂时拿不到）。鉴权失败且续期没换到、需要升级、配置错误、被踢等终态错误不在内。
/// IM SDK 判断「核心保留了会话」也用这一份。
pub fn link_keeps_session(error: &CoreSdkError) -> bool {
    matches!(
        error.code(),
        Some(
            ErrorCode::NetworkUnreachable
                | ErrorCode::ConnectionFailed
                | ErrorCode::ConnectionTimeout
                | ErrorCode::ConnectionClosed
                | ErrorCode::ConnectionRefused
                | ErrorCode::NetworkError
                | ErrorCode::NetworkTimeout
                | ErrorCode::NetworkConnectionLost
                | ErrorCode::Overloaded
                | ErrorCode::ServiceUnavailable
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_failures_the_link_retries_keep_the_session() {
        for code in [
            ErrorCode::NetworkUnreachable,
            ErrorCode::ConnectionFailed,
            ErrorCode::ConnectionTimeout,
            ErrorCode::ConnectionClosed,
            ErrorCode::ConnectionRefused,
            ErrorCode::NetworkError,
            ErrorCode::NetworkTimeout,
            ErrorCode::NetworkConnectionLost,
            ErrorCode::Overloaded,
            ErrorCode::ServiceUnavailable,
        ] {
            assert!(
                link_keeps_session(&CoreSdkError::localized(code, "x")),
                "{code:?}"
            );
        }
        for code in [
            ErrorCode::AuthenticationFailed,
            ErrorCode::TokenExpired,
            ErrorCode::UpgradeRequired,
            ErrorCode::PermissionDenied,
            ErrorCode::ConfigurationError,
            ErrorCode::NotConnected,
        ] {
            assert!(
                !link_keeps_session(&CoreSdkError::localized(code, "x")),
                "{code:?}"
            );
        }
    }

    #[test]
    fn an_overload_carries_the_retry_wait_clamped_to_a_day() {
        let overloaded = CoreSdkError::localized(ErrorCode::Overloaded, "OVERLOADED");
        assert_eq!(retry_after_ms(&overloaded), None);
        let waiting = retrying_after(overloaded, 1_500);
        assert_eq!(retry_after_ms(&waiting), Some(1_500));
        assert_eq!(waiting.code(), Some(ErrorCode::Overloaded));
        assert_eq!(
            retry_after_ms(&retrying_after(waiting, u64::MAX)),
            Some(MAX_RETRY_AFTER_MS)
        );
    }

    fn refusal() -> CoreSdkError {
        CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.example.refused")
    }

    fn param(error: &CoreSdkError) -> Option<&str> {
        match error {
            CoreSdkError::Localized {
                params: Some(params),
                ..
            } => params.get(REFUSED_MESSAGE_IDS).map(String::as_str),
            _ => None,
        }
    }

    #[test]
    fn an_error_names_the_messages_it_refused_in_order_and_once() {
        let error = refusing_messages(
            refusal(),
            [
                "s-2",
                "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b",
                "s-2",
                "msg:42.a_b",
            ],
        );
        assert_eq!(
            refused_message_ids(&error),
            Some(vec![
                "s-2".to_owned(),
                "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b".to_owned(),
                "msg:42.a_b".to_owned(),
            ])
        );
        assert_eq!(error.code(), Some(ErrorCode::InvalidParameter));
        assert_eq!(error.reason(), "sdk.example.refused");
    }

    #[test]
    fn a_list_it_cannot_name_whole_names_nothing() {
        let too_long = "a".repeat(MAX_REFUSED_MESSAGE_ID_BYTES + 1);
        let too_many: Vec<String> = (0..=MAX_REFUSED_MESSAGE_IDS)
            .map(|i| format!("m{i}"))
            .collect();
        let cases: [&[&str]; 6] = [
            &[],
            &["s-1", ""],
            &["s-1", "a,b"],
            &["s-1", "<b>"],
            &["s-1", "id with space"],
            &["s-1", "\u{7f5c}"],
        ];
        for ids in cases {
            assert_eq!(param(&refusing_messages(refusal(), ids)), None, "{ids:?}");
        }
        assert_eq!(
            param(&refusing_messages(refusal(), [too_long.as_str()])),
            None
        );
        assert_eq!(param(&refusing_messages(refusal(), &too_many)), None);
        let most: Vec<String> = too_many[..MAX_REFUSED_MESSAGE_IDS].to_vec();
        assert_eq!(
            refused_message_ids(&refusing_messages(refusal(), &most)).map(|ids| ids.len()),
            Some(MAX_REFUSED_MESSAGE_IDS)
        );
        let edge = "a".repeat(MAX_REFUSED_MESSAGE_ID_BYTES);
        assert!(refused_message_ids(&refusing_messages(refusal(), [edge.as_str()])).is_some());
        assert!(param(&refusing_messages(CoreSdkError::system("boom"), ["s-1"])).is_none());
    }

    #[test]
    fn only_a_well_formed_param_reads_back() {
        for raw in ["", "s-1,", "s-1,,s-2", "s-1, s-2", "s-1;s-2"] {
            let mut params = std::collections::HashMap::new();
            params.insert(REFUSED_MESSAGE_IDS.to_owned(), raw.to_owned());
            let error = CoreSdkError::Localized {
                code: ErrorCode::InvalidParameter,
                reason: "x".into(),
                details: None,
                params: Some(params),
                timestamp: Default::default(),
            };
            assert_eq!(refused_message_ids(&error), None, "{raw:?}");
        }
        assert_eq!(refused_message_ids(&refusal()), None);
        assert_eq!(refused_message_ids(&CoreSdkError::system("boom")), None);
    }
}
