use super::*;

#[test]
fn direct_init_keeps_full_runtime_configuration() {
    let overlay: SdkConfigOverlay = serde_json::from_value(serde_json::json!({
        "endpoints": {"baseUrl": "https://core.example", "websocketUrl": "wss://core.example/ws"},
        "dataUrl": "file:///tmp/flare",
        "appId": "app-a",
        "deviceId": "device-a",
        "app": {"version": "1.2.3"},
        "auth": {"tokenEndpoint": "/auth/issue", "refreshLeadSecs": 90},
        "connectTimeoutSecs": 4,
        "resourceProfile": "mobile",
        "syncBatchSize": 40,
        "initMessageSyncConcurrency": 2,
        "eventBusCapacity": 128,
        "eventDedupeCapacity": 256,
        "messageDedupeCapacity": 512,
        "ackTimeoutSecs": 6,
        "ackMaxRetries": 3,
        "ackMaxInFlight": 12,
        "tlsCaCertPath": "ca.pem",
        "tlsCaCert": "inline-ca",
        "enableMetrics": false
    }))
    .unwrap();
    let config = merge_sdk_config(Some(&overlay));
    assert_eq!(config.endpoints, overlay.endpoints);
    assert_eq!(overlay.data_url.as_deref(), Some("file:///tmp/flare"));
    assert_eq!(config.app_id, overlay.app_id);
    assert_eq!(config.device_id, overlay.device_id);
    assert_eq!(Some(config.app), overlay.app);
    assert_eq!(config.auth, overlay.auth);
    assert_eq!(config.connect_timeout_secs, Some(4));
    assert_eq!(config.resource_profile, SdkResourceProfile::Mobile);
    assert_eq!(config.sync_batch_size, Some(40));
    assert_eq!(config.init_message_sync_concurrency, Some(2));
    assert_eq!(config.event_bus_capacity, Some(128));
    assert_eq!(config.event_dedupe_capacity, Some(256));
    assert_eq!(config.message_dedupe_capacity, Some(512));
    assert_eq!(config.ack_timeout_secs, Some(6));
    assert_eq!(config.ack_max_retries, Some(3));
    assert_eq!(config.ack_max_in_flight, Some(12));
    assert_eq!(config.tls_ca_cert_path, overlay.tls_ca_cert_path);
    assert_eq!(config.tls_ca_cert, overlay.tls_ca_cert);
    assert!(!config.enable_metrics);
}

/// 应用信息走 camelCase 的 `app` 对象（各端 init 都这么传）；给了就整体替换构建期的值，
/// 没给保留构建期的，两边都没有就保持为空——绝不回退成假版本号。
#[test]
fn app_overlay_merges_onto_configured_config() {
    let overlay: SdkConfigOverlay = crate::domain::content::policy::json::from_value(serde_json::json!({
            "app": { "version": "3.2.1", "build": 30201, "distribution": "appstore", "channel": "stable" }
        }))
        .expect("camelCase app object");
    let app = overlay.app.clone().unwrap();
    assert_eq!(app.version.as_deref(), Some("3.2.1"));
    assert_eq!(app.build, Some(30201));
    assert_eq!(app.distribution.as_deref(), Some("appstore"));
    assert_eq!(app.channel.as_deref(), Some("stable"));

    let configured = SdkConfig::builder()
        .app(SdkAppConfig {
            version: Some("3.0.0".into()),
            build: Some(30000),
            distribution: Some("direct".into()),
            channel: None,
            ..Default::default()
        })
        .build();
    let merged = merge_sdk_config_onto(configured.clone(), Some(&overlay));
    assert_eq!(merged.app, app);
    let merged = merge_sdk_config_onto(configured.clone(), Some(&SdkConfigOverlay::default()));
    assert_eq!(merged.app, configured.app);
    assert_eq!(merge_sdk_config(None).app, SdkAppConfig::default());
}

#[test]
fn overlay_preserves_the_endpoint_group() {
    let overlay: SdkConfigOverlay = serde_json::from_value(serde_json::json!({
            "endpoints": { "baseUrl": "https://example.com/api", "websocketUrl": "wss://example.com/ws" },
            "connectTimeoutSecs": 8
        })).unwrap();
    let merged = merge_sdk_config(Some(&overlay));
    assert_eq!(merged.endpoints, overlay.endpoints);
    assert_eq!(merged.connect_timeout_secs, Some(8));
}

#[test]
fn endpoint_origin_follows_the_selected_group_across_overlays() {
    let mut selected: SdkConfigOverlay = serde_json::from_value(serde_json::json!({
        "endpoints": { "baseUrl": "https://example.com", "websocketUrl": "wss://example.com/ws" },
        "endpointDevelopmentMode": false
    }))
    .unwrap();
    let config = merge_sdk_config(Some(&selected));
    let kept = merge_sdk_config_onto(config, Some(&SdkConfigOverlay::default()));
    assert_eq!(kept.endpoint_development_mode, Some(false));

    selected.endpoint_development_mode = None;
    let direct = merge_sdk_config_onto(kept, Some(&selected));
    assert_eq!(direct.endpoint_development_mode, None);
}
