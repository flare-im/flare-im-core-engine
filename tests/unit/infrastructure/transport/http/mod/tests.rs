use super::{HttpApiResponse, http_error_from_response_status, unwrap_optional_api_response};
use crate::error::ErrorCode;

#[test]
fn http_error_preserves_typed_status_code_and_machine_reason() {
    for (status, reason) in [(403, "FORBIDDEN"), (404, "NOT_FOUND"), (400, "VALIDATION")] {
        let error = http_error_from_response_status(
            status,
            &format!(r#"{{"code":4003,"reason":"{reason}","message":"diagnostic only"}}"#),
        );
        assert_eq!(error.code(), Some(ErrorCode::GeneralError));
        let params = error.as_localized().unwrap().params.unwrap();
        assert_eq!(params.len(), 3);
        assert_eq!(params["httpStatus"], status.to_string());
        assert_eq!(params["remoteCode"], "4003");
        assert_eq!(params["machineReason"], reason);
        assert!(!params.values().any(|value| value.contains("diagnostic")));
    }
}

#[test]
fn malformed_http_error_has_status_but_no_invented_machine_reason() {
    for body in [
        "not JSON",
        r#"{"reason":"FORBIDDEN"}"#,
        r#"{"code":"4003"}"#,
    ] {
        let error = http_error_from_response_status(503, body);
        let params = error.as_localized().unwrap().params.unwrap();
        assert_eq!(params.len(), 1);
        assert_eq!(params["httpStatus"], "503");
    }
}

#[test]
fn untrusted_reason_and_extra_fields_are_not_machine_metadata() {
    for reason in ["Bearer secret", "forbidden", "A=B", "", &"A".repeat(65)] {
        let body = serde_json::json!({
            "code": 4003,
            "reason": reason,
            "message": "password=private",
            "Authorization": "Bearer private",
            "token": "private",
            "data": {"credential": "private"}
        });
        let error = http_error_from_response_status(403, &body.to_string());
        let params = error.as_localized().unwrap().params.unwrap();
        assert_eq!(params.len(), 2);
        assert!(!params.contains_key("machineReason"));
        assert!(!params.values().any(|value| value.contains("private")));
    }
}

#[test]
fn optional_response_accepts_successful_null_data() {
    let response: HttpApiResponse<String> =
        serde_json::from_str(r#"{"code":0,"data":null}"#).unwrap();

    assert_eq!(
        unwrap_optional_api_response(response, "get optional").unwrap(),
        None
    );
}

#[test]
fn optional_response_preserves_present_data() {
    let response: HttpApiResponse<String> =
        serde_json::from_str(r#"{"code":0,"data":"present"}"#).unwrap();

    assert_eq!(
        unwrap_optional_api_response(response, "get optional").unwrap(),
        Some("present".to_string())
    );
}

/// wasm 端的请求超时与原生超时归为同一类错误：同为系统错误、没有错误码，
/// 尤其不是 `NetworkUnreachable`（那表示「肯定没发出去」，调用方会放心重发）。
///
/// 原生一侧用真实的 reqwest 超时：本机监听但从不应答的端口（内核完成握手，请求发出后
/// 永远等不到响应），客户端总时限 200 ms。
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn wasm_request_timeout_maps_like_a_native_timeout() {
    use super::http_client::send_failure;
    use super::{HTTP_REQUEST_TIMEOUT, request_timed_out};
    use crate::error::CoreSdkError;

    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("bind silent listener");
    let url = format!("http://{}/api/v1/ping", silent.local_addr().unwrap());
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_millis(200))
        .build()
        .unwrap();
    let native_error = client.get(&url).send().await.expect_err("never answered");
    assert!(native_error.is_timeout(), "{native_error}");
    let native = send_failure(native_error);

    let wasm = request_timed_out("GET", &url, HTTP_REQUEST_TIMEOUT);

    assert!(matches!(native, CoreSdkError::System(_)), "{native:?}");
    assert!(matches!(wasm, CoreSdkError::System(_)), "{wasm:?}");
    assert_eq!(wasm.code(), native.code());
    assert_ne!(wasm.code(), Some(ErrorCode::NetworkUnreachable));
    assert!(wasm.reason().contains("timed out"), "{}", wasm.reason());
    drop(silent);
}
