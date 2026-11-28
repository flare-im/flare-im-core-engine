use crate::runtime::assembler::device_config::SdkConfig;
use crate::runtime::link::probe::LinkProbe;
#[test]
fn applies_the_connection_heartbeat_and_probe_window() {
    let heartbeat = crate::domain::link::model::LinkHeartbeat {
        interval: Duration::from_secs(45),
        timeout: Duration::from_secs(150),
        background_interval: Duration::from_secs(300),
    };
    let config = link_heartbeat_config(
        heartbeat,
        Duration::from_secs(7),
        HeartbeatAppState::Foreground,
    );
    assert_eq!(config.effective_interval(), Duration::from_secs(45));
    assert_eq!(config.timeout, Duration::from_secs(150));
    assert_eq!(config.probe_timeout, Duration::from_secs(7));
    assert_eq!(
        config.background().effective_interval(),
        Duration::from_secs(300)
    );
}

use super::*;

/// 连接状态查询绝不能在 async 上下文里再阻塞一次。
///
/// 这条钉的是**源码形态**而不是运行时行为：真正的失败要连上网关、跑在
/// current-thread runtime 上、等一个心跳周期才会暴露（表现为任务被 panic 打死、
/// 心跳记账停更、连接自我判超时），单测里复现代价过高。
/// 而形态判据是确定的：这个函数已经是 async，就必须用 `_async` 版本。
#[test]
fn is_connected_never_blocks_inside_async() {
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/infrastructure/transport/socket/socket_client.rs"
    ));
    let start = source
        .find("pub async fn is_connected(")
        .expect("is_connected 必须存在");
    let body = &source[start..start + 700];
    assert!(
        body.contains("is_connected_async().await"),
        "async 上下文里必须 await 异步版本"
    );
    assert!(
        !body.contains("client.is_connected(),"),
        "同步版内部是 block_in_place + block_on，在 async 里调用会 panic 或占住 worker"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_device_platform_separates_mobile_platforms() {
    assert_eq!(native_device_platform("ios", ""), DevicePlatform::IOS);
    assert_eq!(
        native_device_platform("android", ""),
        DevicePlatform::Android
    );
    for os in ["macos", "windows", "linux", "freebsd"] {
        assert_eq!(native_device_platform(os, ""), DevicePlatform::PC);
        assert_eq!(native_device_platform(os, "gnu"), DevicePlatform::PC);
    }
    assert_eq!(
        native_device_platform("linux", "ohos"),
        DevicePlatform::HarmonyOS
    );
    assert_eq!(
        sdk_device_info(&SdkConfig::default(), DeviceLinkState::Active).platform,
        native_device_platform(std::env::consts::OS, TARGET_ENV)
    );
}

#[test]
fn sdk_device_info_requests_platform_exclusive_sessions() {
    let info = sdk_device_info(&SdkConfig::default(), DeviceLinkState::Active);

    assert_eq!(
        info.metadata.get("desired_conflict_strategy"),
        Some(&"platform_exclusive".to_string())
    );
}

/// 没配应用版本就不报：以前写死的 "1.0.0" 不能再出现；引擎版本始终报。
#[test]
fn sdk_device_info_reports_no_app_version_unless_configured() {
    let info = sdk_device_info(&SdkConfig::default(), DeviceLinkState::Active);

    assert_eq!(info.app_version, None);
    assert!(!info.metadata.contains_key("app_build"));
    #[cfg(not(target_arch = "wasm32"))]
    assert!(!info.metadata.contains_key("distribution"));
    assert_eq!(
        info.metadata.get("sdk_version").map(String::as_str),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

/// 服务端按 `app_version` / `app_build` / `distribution` / `sdk_version` 这几个键读取，
/// 构建号以十进制字符串上报。
#[test]
fn sdk_device_info_carries_the_configured_app_version() {
    let config = SdkConfig::builder()
        .app(crate::domain::config::SdkAppConfig {
            version: Some("3.2.1".into()),
            build: Some(30201),
            distribution: Some("appstore".into()),
            channel: Some("stable".into()),
            ..Default::default()
        })
        .build();
    let info = sdk_device_info(&config, DeviceLinkState::Active);

    assert_eq!(info.app_version.as_deref(), Some("3.2.1"));
    assert_eq!(
        info.metadata.get("app_build").map(String::as_str),
        Some("30201")
    );
    assert_eq!(
        info.metadata.get("distribution").map(String::as_str),
        Some("appstore")
    );
    assert_eq!(
        info.metadata.get("sdk_version").map(String::as_str),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(
        info.metadata
            .get("desired_conflict_strategy")
            .map(String::as_str),
        Some("platform_exclusive")
    );
}

/// CONNECT 带初始设备状态：小写文本 `active`、`standby` 或 `deferred`。服务端按这三个字面值读取；
/// 角标等其余内容留给连上之后的上报。
#[test]
fn connect_metadata_carries_the_initial_device_state() {
    for (state, text) in [
        (DeviceLinkState::Active, "active"),
        (DeviceLinkState::Standby, "standby"),
        (DeviceLinkState::Deferred, "deferred"),
    ] {
        let info = sdk_device_info(&SdkConfig::default(), state);
        assert_eq!(
            info.metadata
                .get(metadata_keys::DEVICE_STATE)
                .map(String::as_str),
            Some(text),
            "{state:?}"
        );
    }
}

/// 没有在用的连接时验活什么也不做，也不报「探过了」。
#[tokio::test]
async fn link_probe_is_a_no_op_without_a_connection() {
    let transport = SocketTransport::new(SdkConfig::default());
    assert!(!transport.probe_link().await);
    transport.link_probe().request_probe();
}

/// 没有连接时托管关闭什么也不做。
#[tokio::test]
async fn parking_without_a_connection_is_a_no_op() {
    let transport = SocketTransport::new(SdkConfig::default());
    transport.disconnect_parked().await;
    assert!(!transport.is_connected().await);
}
