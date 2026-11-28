use super::*;

/// 五端只传 JSON overlay：`auth` 在就是 SDK 托管，按 camelCase 进来并落到 SdkConfig.auth；
/// `tokenEndpoint` 是 Core API 上的签发路径，不给用标准路径，绝对地址是配置错误。
#[test]
fn auth_overlay_round_trips_and_merges() {
    let overlay: SdkConfigOverlay =
        serde_json::from_str(r#"{"auth":{"refreshLeadSecs":120}}"#).unwrap();
    let auth = overlay.auth.as_ref().unwrap();
    assert_eq!(auth.refresh_lead().as_secs(), 120);
    assert_eq!(auth.token_path().unwrap(), "/api/v1/auth/tokens");
    let merged = merge_sdk_config(Some(&overlay));
    assert_eq!(merged.auth.as_ref(), Some(auth));

    let custom: SdkConfigOverlay =
        serde_json::from_str(r#"{"auth":{"tokenEndpoint":"/auth/v2/tokens/"}}"#).unwrap();
    assert_eq!(
        custom.auth.unwrap().token_path().unwrap(),
        "/auth/v2/tokens"
    );
    for absolute in ["http://h/api", "//h/api", "api/v1/auth/tokens"] {
        let auth = crate::domain::config::SdkAuthConfig {
            token_endpoint: Some(absolute.into()),
            ..Default::default()
        };
        assert_eq!(
            auth.token_path().unwrap_err().code(),
            Some(ErrorCode::ConfigurationError),
            "{absolute}"
        );
    }

    let none: SdkConfigOverlay = serde_json::from_str(r#"{}"#).unwrap();
    assert!(none.auth.is_none());
    assert!(merge_sdk_config(Some(&none)).auth.is_none());
}

/// 设备只来自宿主：overlay 没给就一直不给，登录重建（以构建期配置作底再叠 overlay）也
/// 不会凭空多出一台设备；给了就原样带过去，构建期的值也不被没有设备的 overlay 抹掉。
#[test]
fn a_device_comes_only_from_the_host() {
    let none: SdkConfigOverlay = serde_json::from_str(r#"{}"#).unwrap();
    let first = merge_sdk_config(Some(&none));
    let rebuilt = merge_sdk_config_onto(first.clone(), Some(&none));
    assert_eq!(first.device_id, None);
    assert_eq!(rebuilt.device_id, None);
    assert_eq!(
        first.effective_device_id(),
        rebuilt.effective_device_id(),
        "one process without a device of the host's is one device"
    );

    let named: SdkConfigOverlay = serde_json::from_str(r#"{"deviceId":"device-a"}"#).unwrap();
    assert_eq!(
        merge_sdk_config(Some(&named)).device_id.as_deref(),
        Some("device-a")
    );
    let built = SdkConfig::builder().device_id("device-b").build();
    assert_eq!(
        merge_sdk_config_onto(built, Some(&none))
            .device_id
            .as_deref(),
        Some("device-b")
    );
}

/// 没有显式 token：明确报配置错误，绝不本地签发，也不读进程环境。
#[test]
fn no_token_source_is_a_configuration_error_not_a_local_mint() {
    let err = resolve_connect_token("u", None).unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::ConfigurationError));
    assert!(err.to_string().contains("sdk_config.auth"), "{err}");
}
