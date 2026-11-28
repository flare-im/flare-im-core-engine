use super::*;
use crate::infrastructure::transport::http::http_error_from_response_status;

#[test]
fn retries_network_failures_without_retrying_hard_rejections() {
    for status in [408, 429, 500, 502, 503, 504, 520, 522, 523, 524] {
        assert!(retryable_upload_error(&http_error_from_response_status(
            status, ""
        )));
    }
    for status in [400, 401, 403, 404, 413, 422] {
        assert!(!retryable_upload_error(&http_error_from_response_status(
            status, ""
        )));
    }
    for code in [
        ErrorCode::NetworkUnreachable,
        ErrorCode::NetworkUncertain,
        ErrorCode::OperationTimeout,
    ] {
        assert!(retryable_upload_error(&CoreSdkError::localized(
            code, "test"
        )));
    }
    assert!(!retryable_upload_error(&CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        "test"
    )));
}

#[test]
fn retries_only_expired_core_credentials() {
    for (reason, should_retry) in [
        ("TOKEN_EXPIRED", true),
        ("TOKEN_REVOKED", false),
        ("UNAUTHORIZED", false),
    ] {
        let body = serde_json::json!({"code": 401, "reason": reason, "message": ""});
        let error = http_error_from_response_status(401, &body.to_string());
        assert_eq!(retryable_upload_error(&error), should_retry, "{reason}");
    }
}
