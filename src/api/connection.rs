use std::time::Duration;

use flare_im_transport::HeartbeatAppState;

use super::IMClient;
use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::error::Result;
use crate::events::ConnectionStatus;

pub use crate::runtime::session::{NetworkChangeEvent, ServerClockEstimate};

impl IMClient {
    /// Replace the complete host-selected address group for this Core deployment.
    pub async fn replace_endpoints(&self, endpoints: CoreEndpoints) -> Result<EndpointUpdate> {
        self.replace_link_endpoints(endpoints).await
    }

    /// 当前连接状态（`connection://status` 的最新值）。没有会话时为 `idle`。
    pub async fn connection_status(&self) -> ConnectionStatus {
        self.link_status().await
    }

    /// Most recent outbound session traffic. Zero means no packet has been sent.
    pub async fn last_outbound_activity_at_ms(&self) -> u64 {
        self.link_last_outbound_activity().await
    }

    /// 横幅「立即重试」：重置退避，立即一轮。在线、正在连接或已终止时不打断。
    pub fn reconnect_now(&self) -> impl std::future::Future<Output = Result<()>> + use<> {
        let client = self.clone();
        let generation = self.session_generation_snapshot();
        async move { client.retry_link(generation).await }
    }

    /// Applies a host-selected IM transport policy without replacing the session.
    pub async fn set_protocol_mode(&self, mode: &str) -> Result<()> {
        self.set_link_protocol(mode).await
    }

    /// 平台网络状态变化通知（`connection.notify_network_change`）。
    ///
    /// `interface` + `fingerprintHint` 决定网络指纹：健康记录按网络分开（同一接入点 Wi-Fi 下好、某运营商
    /// 蜂窝下差是常态）。不可用时链路挂起、发件箱计时冻结；恢复时对仍在的连接立即验活（旧路径上的连接
    /// 常被中间设备静默丢弃），并按新网络的健康记录决定是否换接入点。怎么恢复由链路状态机决定，
    /// 这里只转告。
    pub async fn notify_network_change(&self, event: NetworkChangeEvent) -> Result<()> {
        self.report_network_change(event).await
    }

    /// 应用前后台状态（`lifecycle.set_app_state`）。进入后台拉长心跳、同步降配、健康簿落盘；
    /// 回到前台恢复心跳并立即验活当前连接，停在退避里的链路立即重试，同时做一次前台收敛。
    ///
    /// 进后台即托管的平台（iOS）上，进后台的这一次调用等托管交接收尾才返回（交接每一步都有时限，
    /// 合计约 3.5 秒）：平台包据此恰好持有这么久的后台执行。其它平台立即返回。
    pub async fn set_app_state(&self, state: HeartbeatAppState) -> Result<()> {
        self.update_app_state(state).await
    }

    /// 更新 NAT 空闲超时探测结果。传入 `None` 表示清除探测值。
    pub async fn set_heartbeat_nat_timeout(&self, timeout: Option<Duration>) -> Result<()> {
        self.update_heartbeat_nat_timeout(timeout).await
    }

    /// 当前实际心跳间隔；未连接时返回 `None`。
    pub async fn heartbeat_effective_interval(&self) -> Result<Option<Duration>> {
        self.link_heartbeat_interval().await
    }

    /// 服务端时钟的估计，从长连接下行帧的服务端时间戳得来（见 [`crate::runtime::link::server_clock::ServerClock`]）。
    ///
    /// 服务端签发的时刻（截止时间、倒计时的终点、冷却结束的时刻）是服务端时钟上的值：宿主拿它们和
    /// 「本机时间 + `offset_ms`」比，而不是和本机时间比，设备时钟快了慢了都不会提前或推迟到点。
    /// 没有会话、或本次会话还没收到服务端的载荷帧时 `estimated` 为 false、`offset_ms` 为 0；宿主此时
    /// 沿用自己上一次拿到的估计，没有就用本机时钟。
    pub async fn server_clock(&self) -> ServerClockEstimate {
        self.read_server_clock().await
    }
}

/// 这台设备在 CONNECT 里报的平台（`web`、`pc`、`ios`、`android`、`harmonyos`）。
///
/// IM SDK 等上层 SDK 在宿主没给平台时用它填 `x-flare-platform`，HTTP 门禁与 CONNECT 门禁就按同一个
/// 平台判定。
pub fn connect_platform() -> String {
    crate::infrastructure::transport::socket::socket_client::connect_device_platform()
        .as_str()
        .to_string()
}
