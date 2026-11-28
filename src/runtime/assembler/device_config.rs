//! Runtime device identity and the configured host-facing SDK types.

use crate::domain::config::{SdkConfigBuilderFor, SdkConfigFor, port::DeviceIdentity};

#[derive(Clone, Debug)]
pub struct PlatformDeviceIdentity;

impl DeviceIdentity for PlatformDeviceIdentity {
    type ConfiguredId = String;

    fn fallback_device_id() -> &'static str {
        process_fallback_device_id()
    }
}

pub type SdkConfig = SdkConfigFor<PlatformDeviceIdentity>;
pub type SdkConfigBuilder = SdkConfigBuilderFor<PlatformDeviceIdentity>;

fn new_default_device_id() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let millis = crate::runtime::executor::now_millis();
        format!("sdk-device-{}-{millis:x}", std::process::id())
    }
    #[cfg(target_arch = "wasm32")]
    {
        format!("sdk-web-{}", uuid::Uuid::new_v4())
    }
}

/// 未配置 `device_id` 时的进程级兜底标识（**同一进程内恒定**）。
///
/// 曾经每次调用都新生成一个值，后果有二：
/// 1. 每次重连都以「新设备」身份上报 → 服务端设备表被无限刷入僵尸设备；
/// 2. 与登录时签进 token 的 device_id 必然不等 → 网关按设备绑定判定拒绝连接，
///    这正是「device_id 只能传空」这一绕过手法的由来（多端互踢语义因此做不了）。
///
/// 进程级恒定只解决 (1) 和进程内一致性：**跨重启仍会变**。要拿到 token 绑定与
/// 多端互踢，宿主必须提供按平台持久化的稳定值（iOS keychain / Android SharedPreferences /
/// Web localStorage / 桌面配置文件），经 `SdkConfigOverlay.device_id` 传入，
/// 并把**同一个值**用于业务层登录——见 `SdkConfig::effective_device_id`。
fn process_fallback_device_id() -> &'static str {
    static FALLBACK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FALLBACK.get_or_init(|| {
        let id = new_default_device_id();
        tracing::warn!(
            device_id = %id,
            "no device_id configured; using an ephemeral per-process id. \
             Token device binding and multi-device kick are unavailable until the host \
             supplies a persisted SdkConfigOverlay.device_id and uses the same value at login."
        );
        id
    })
}

pub(crate) type SocketTransport =
    crate::infrastructure::transport::SocketTransport<PlatformDeviceIdentity>;
