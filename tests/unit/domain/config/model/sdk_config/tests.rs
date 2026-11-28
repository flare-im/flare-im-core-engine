use super::*;
use crate::runtime::assembler::device_config::{PlatformDeviceIdentity, SdkConfig};

/// 默认配置不编造应用版本：版本、构建号、渠道都留空，由宿主或平台包填；也没有任何地址。
#[test]
fn a_default_config_names_no_app_version_and_no_address() {
    let config = SdkConfig::default();
    assert_eq!(config.app, SdkAppConfig::default());
    assert_eq!(config.effective_app_version(), None);
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(config.effective_distribution(), None);
    assert!(config.endpoints.is_none());
    let json = serde_json::to_value(&config).unwrap();
    for key in ["app", "access", "ws_url", "http_url", "quic_url"] {
        assert!(json.get(key).is_none(), "{key} in {json}");
    }
}

#[test]
fn app_fields_ignore_blank_values() {
    let config = SdkConfig::builder()
        .app(SdkAppConfig {
            version: Some("  ".into()),
            distribution: Some(String::new()),
            ..Default::default()
        })
        .build();
    assert_eq!(config.effective_app_version(), None);
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(config.effective_distribution(), None);

    let config = SdkConfig::builder()
        .app(SdkAppConfig {
            version: Some(" 3.2.1 ".into()),
            build: Some(30201),
            distribution: Some("play".into()),
            channel: Some("beta".into()),
            ..Default::default()
        })
        .build();
    assert_eq!(config.effective_app_version().as_deref(), Some("3.2.1"));
    assert_eq!(config.app.build, Some(30201));
    assert_eq!(config.effective_distribution().as_deref(), Some("play"));
}

/// 握手时限的本机覆盖夹在清单同样的上下限里；不设时用清单。
#[test]
fn connect_timeout_override_is_clamped() {
    assert_eq!(SdkConfig::default().connect_timeout_override_ms(), None);
    let config = SdkConfig {
        connect_timeout_secs: Some(1),
        ..SdkConfig::default()
    };
    assert_eq!(config.connect_timeout_override_ms(), Some(2_000));
}

#[test]
fn mobile_resource_profile_uses_conservative_sync_budget() {
    let config = SdkConfig {
        resource_profile: SdkResourceProfile::Mobile,
        ..SdkConfig::default()
    };

    assert_eq!(config.runtime_resources().sync_batch_size, 80);
    assert_eq!(config.runtime_resources().init_message_sync_concurrency, 2);
    assert_eq!(config.runtime_resources().event_bus_capacity, 512);
    assert_eq!(config.runtime_resources().event_dedupe_capacity, 1024);
    assert_eq!(config.runtime_resources().message_dedupe_capacity, 2048);
    assert_eq!(config.sync_batch_size(), 80);
    assert_eq!(config.init_message_sync_concurrency(), 2);
}

#[test]
fn explicit_resource_overrides_win_over_profile_defaults() {
    let config = SdkConfig {
        resource_profile: SdkResourceProfile::Mobile,
        sync_batch_size: Some(32),
        init_message_sync_concurrency: Some(1),
        event_bus_capacity: Some(128),
        event_dedupe_capacity: Some(256),
        message_dedupe_capacity: Some(512),
        ..SdkConfig::default()
    };

    assert_eq!(config.runtime_resources().sync_batch_size, 32);
    assert_eq!(config.runtime_resources().init_message_sync_concurrency, 1);
    assert_eq!(config.runtime_resources().event_bus_capacity, 128);
    assert_eq!(config.runtime_resources().event_dedupe_capacity, 256);
    assert_eq!(config.runtime_resources().message_dedupe_capacity, 512);
}

#[test]
fn ca_trust_is_only_present_with_a_configured_ca() {
    assert!(SdkConfig::default().ca_trust_tls_config().is_none());

    let config = SdkConfig {
        tls_ca_cert_path: Some("/tmp/flare-ca.crt".to_string()),
        ..SdkConfig::default()
    };
    let tls = config.ca_trust_tls_config().expect("CA configured");
    assert_eq!(
        tls.ca_cert_path.as_deref(),
        Some(std::path::Path::new("/tmp/flare-ca.crt"))
    );
    assert!(!tls.has_certificate_pins());
    assert!(tls.requires_custom_client_tls());
}

/// 全局配置只给信任根；钉扎按接入点来自清单，配置里没有入口。
#[test]
fn core_tls_config_carries_the_ca_and_never_pins() {
    let config = SdkConfig {
        tls_ca_cert_path: Some("/tmp/flare-ca.crt".to_string()),
        ..SdkConfig::default()
    };

    let tls = config.core_tls_config();

    assert_eq!(
        tls.ca_cert_path.as_deref(),
        Some(std::path::Path::new("/tmp/flare-ca.crt"))
    );
    assert!(!tls.has_certificate_pins());
    assert!(
        !SdkConfig::default()
            .core_tls_config()
            .requires_custom_client_tls()
    );
}

#[test]
fn effective_device_id_prefers_explicit_value_and_has_default() {
    let default_id = SdkConfig::default().effective_device_id();
    assert!(!default_id.trim().is_empty());

    let explicit = SdkConfig {
        device_id: Some("device-42".to_string()),
        ..SdkConfig::default()
    };
    assert_eq!(explicit.effective_device_id(), "device-42");
}

/// 兜底 device_id 必须在进程内恒定。此前每次调用新生成 → 每次重连都以「新设备」
/// 上报（服务端设备表被刷入僵尸设备），且与登录时签进 token 的值必然不等
/// （网关设备绑定校验拒连，逼出「device_id 传空」的绕过手法）。
#[test]
fn fallback_device_id_is_stable_within_the_process() {
    let first = SdkConfig::default().effective_device_id();
    let second = SdkConfig::default().effective_device_id();
    assert_eq!(
        first, second,
        "a device is one device: the fallback must not change between calls or reconnects"
    );
    assert_eq!(first, PlatformDeviceIdentity::fallback_device_id());
    let blank = SdkConfig {
        device_id: Some("   ".to_string()),
        ..SdkConfig::default()
    };
    assert_eq!(blank.effective_device_id(), first);
}

/// 默认配置不替宿主编造设备：`device_id` 留空，连接取进程级兜底。默认值若自己铸一个 id，
/// 每份默认配置就是一台新设备（兜底被绕开），推送与 token 绑定还会把这个临时 id 当成宿主
/// 持久化的稳定值。
#[test]
fn a_default_config_names_no_device() {
    for config in [
        SdkConfig::default(),
        SdkConfig::with_endpoints(CoreEndpoints {
            base_url: "https://h".into(),
            websocket_url: "wss://h/ws".into(),
            quic_url: None,
            media_base_url: None,
            service_base_urls: Default::default(),
        }),
        SdkConfig::builder().tenant_id("0").build(),
    ] {
        assert_eq!(config.device_id, None);
        assert_eq!(
            config.effective_device_id(),
            PlatformDeviceIdentity::fallback_device_id()
        );
        let json = serde_json::to_value(&config).unwrap();
        assert!(json.get("device_id").is_none(), "{json}");
    }
    assert_eq!(
        SdkConfig::builder()
            .device_id("device-42")
            .build()
            .effective_device_id(),
        "device-42"
    );
}
