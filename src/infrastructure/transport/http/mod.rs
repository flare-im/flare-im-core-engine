#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod capability_grpc;
#[cfg(test)]
#[path = "../../../../tests/support/core_token.rs"]
pub(crate) mod core_token;
#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/core_token/tests.rs"]
mod core_token_tests;
#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/credential_scope/tests.rs"]
mod credential_scope_tests;
pub mod http_client;
#[cfg(target_arch = "wasm32")]
pub mod http_client_wasm;
pub mod media_dto;
mod private_download;
pub(crate) mod read_receipt_api;
pub(crate) mod retention;
pub mod router;
#[cfg(not(target_arch = "wasm32"))]
mod service_download;
pub mod service_http;
mod service_transfer;
#[cfg(target_arch = "wasm32")]
mod wasm_upload_progress;
pub use http_client::{CoreBearerRenewal, HttpClient, HttpRequestContext, SentBytesCallback};
pub use media_dto::{
    AbortDirectUploadHttpRequest, CommitDirectUploadPartsHttpRequest,
    CommitDirectUploadPartsHttpResponse, CompleteDirectUploadHttpRequest, DeleteFileHttpRequest,
    DeleteFileHttpResponse, DirectUploadTransportKindHttp, FileInfoHttpResponse,
    GetDirectUploadStatusHttpResponse, GetFileUrlHttpRequest, GetFileUrlHttpResponse,
    InitiateDirectUploadHttpRequest, InitiateDirectUploadHttpResponse,
    PresignDirectUploadPartsHttpRequest, PresignDirectUploadPartsHttpResponse,
    PresignedUploadPartHttp, UploadFileHttpResponse, UploadFileMetadataHttp, UploadedPartInfoHttp,
};

use crate::error::{CoreSdkError, ErrorCode, Result};

/// Header carrying the idempotency key for a write request.
pub const IDEMPOTENCY_KEY_HEADER: &str = "Idempotency-Key";

/// Creates a key for one logical write. Reuse the key when retrying that write.
pub fn new_idempotency_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Encode an opaque HTTP path segment. URL parsers normalize standalone dot segments.
pub(crate) fn encode_path_segment(value: &str) -> Option<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;

    fn unreserved(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~')
    }

    if matches!(value, "" | "." | "..") {
        return None;
    }
    if value.bytes().all(unreserved) {
        return Some(Cow::Borrowed(value));
    }

    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if unreserved(byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    Some(Cow::Owned(encoded))
}

/// 单次 HTTP 请求的总时限（从发起到读完响应体），原生与 wasm 共用。
pub(crate) const HTTP_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// 原生端建连时限。浏览器 `fetch` 没有独立的建连阶段，只受 [`HTTP_REQUEST_TIMEOUT`] 约束。
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const HTTP_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// 请求超过总时限被放弃时的错误（wasm 用；原生由 reqwest 报超时，经 `send_failure` 得到同一类）。
///
/// 两端都使用 `NetworkTimeout`。调用方无法据此判断服务端是否已处理请求。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn request_timed_out(
    method: &str,
    url: &str,
    after: std::time::Duration,
) -> CoreSdkError {
    CoreSdkError::localized(
        crate::error::ErrorCode::NetworkTimeout,
        format!("http request failed: {method} {url}: timed out after {after:?}"),
    )
}

/// SDK 统一 HTTP 包装响应（与 gateway ApiResponse 对齐）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HttpApiResponse<T> {
    pub code: i32,
    pub data: Option<T>,
    pub reason: Option<String>,
    pub message: Option<String>,
}

impl<T> HttpApiResponse<T> {
    #[inline]
    pub fn is_success(&self) -> bool {
        self.code == 0
    }
}

/// 非 2xx 时保留兼容的诊断文案，并提供与文案无关的 HTTP 错误元数据。
///
/// 机器元数据仅包含状态码、远端数字码和有界的 reason 标识，不携带响应正文、
/// message 或 HTTP headers。跨语言调用方不能凭“发生了异常”推断权限拒绝。
pub fn http_error_from_response_status(status: u16, body: &str) -> CoreSdkError {
    let parsed =
        crate::domain::content::policy::json::from_str::<HttpApiResponse<serde_json::Value>>(body)
            .ok();
    let mut metadata = std::collections::HashMap::new();
    metadata.insert("httpStatus".to_string(), status.to_string());
    let detail = if let Some(parsed) = parsed {
        metadata.insert("remoteCode".to_string(), parsed.code.to_string());
        let reason = parsed.reason.unwrap_or_default();
        if is_machine_reason(&reason) {
            metadata.insert("machineReason".to_string(), reason.clone());
        }
        if reason.contains('.')
            && reason.len() <= 192
            && reason
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        {
            metadata.insert("pluginReason".to_owned(), reason.clone());
        }
        let message = parsed.message.unwrap_or_default();
        match (reason.is_empty(), message.is_empty()) {
            (true, true) => String::new(),
            (false, true) => reason,
            (true, false) => message,
            (false, false) => format!("{reason}: {message}"),
        }
    } else {
        String::new()
    };
    let mut error = CoreSdkError::general_error(if detail.is_empty() {
        format!("http status not success: {status}")
    } else {
        format!("http status not success: {status} ({detail})")
    });
    if let CoreSdkError::Localized { params, .. } = &mut error {
        *params = Some(metadata);
    }
    error
}

fn is_machine_reason(reason: &str) -> bool {
    !reason.is_empty()
        && reason.len() <= 64
        && reason.as_bytes()[0].is_ascii_uppercase()
        && reason
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

/// 解析标准 HttpApiResponse：非 0 code 返回 CoreSdkError，成功返回 data。
pub fn unwrap_api_response<T>(body: HttpApiResponse<T>, action: &str) -> Result<T> {
    if !body.is_success() {
        return Err(CoreSdkError::localized(
            ErrorCode::GeneralError,
            format!(
                "{action} failed: {} {}",
                body.reason.unwrap_or_default(),
                body.message.unwrap_or_default()
            )
            .trim()
            .to_string(),
        ));
    }
    body.data
        .ok_or_else(|| CoreSdkError::general_error(format!("{action} response missing data")))
}

/// 解析“成功但业务对象可以不存在”的标准响应。
///
/// JSON 的 `"data": null` 会反序列化为 [`HttpApiResponse::data`] 的 `None`；
/// 这对查询当前有效邀请链接一类接口是正常结果，不能误报为协议缺字段。
pub fn unwrap_optional_api_response<T>(
    body: HttpApiResponse<T>,
    action: &str,
) -> Result<Option<T>> {
    if !body.is_success() {
        return Err(CoreSdkError::localized(
            ErrorCode::GeneralError,
            format!(
                "{action} failed: {} {}",
                body.reason.unwrap_or_default(),
                body.message.unwrap_or_default()
            )
            .trim()
            .to_string(),
        ));
    }
    Ok(body.data)
}

/// 解析无业务 body 的成功响应（DELETE / logout 等）。
///
/// Gateway 对 `()` 成功响应通常序列化为 `"data": null`，不能走 [`unwrap_api_response`]。
pub fn unwrap_void_api_response(body: HttpApiResponse<()>, action: &str) -> Result<()> {
    if !body.is_success() {
        return Err(CoreSdkError::localized(
            ErrorCode::GeneralError,
            format!(
                "{action} failed: {} {}",
                body.reason.unwrap_or_default(),
                body.message.unwrap_or_default()
            )
            .trim()
            .to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/mod/tests.rs"]
mod tests;
