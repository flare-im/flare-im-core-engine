use std::time::Duration;

use flare_im_transport::HeartbeatAppState;

use super::IMClient;
use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::domain::link::model::{
    LinkPolicy, ReachDiagnosis, ReachDiagnosisRequest, ReachFacts, ReachPlan, WakeResult,
};
use crate::error::Result;
use crate::events::ConnectionStatus;

pub use crate::runtime::session::{NetworkChangeEvent, ServerClockEstimate};

impl IMClient {
    /// Replace the complete host-selected address group for this Core deployment.
    pub async fn replace_endpoints(&self, endpoints: CoreEndpoints) -> Result<EndpointUpdate> {
        self.runtime.replace_link_endpoints(endpoints).await
    }

    /// 换链路参数（接入策略的心跳节奏与竞速间隔）：下一条连接起生效，不为它重连。
    pub async fn set_link_policy(&self, policy: LinkPolicy) -> Result<()> {
        self.runtime.set_link_policy(policy).await
    }

    /// 当前连接状态（`connection://status` 的最新值）。没有会话时为 `idle`。
    pub async fn connection_status(&self) -> ConnectionStatus {
        self.runtime.link_status().await
    }

    /// Most recent outbound session traffic. Zero means no packet has been sent.
    pub async fn last_outbound_activity_at_ms(&self) -> u64 {
        self.runtime.link_last_outbound_activity().await
    }

    /// 横幅「立即重试」：重置退避，立即一轮。在线、正在连接或已终止时不打断。
    pub fn reconnect_now(&self) -> impl std::future::Future<Output = Result<()>> + use<> {
        let client = self.clone();
        let generation = self.session_generation_snapshot();
        async move { client.runtime.retry_link(generation).await }
    }

    /// Applies a host-selected IM transport policy without replacing the session.
    pub async fn set_protocol_mode(&self, mode: &str) -> Result<()> {
        self.runtime.set_link_protocol(mode).await
    }

    /// 平台网络状态变化通知（`connection.notify_network_change`）。
    ///
    /// `interface` + `fingerprintHint` 决定网络指纹：健康记录按网络分开（同一接入点 Wi-Fi 下好、某运营商
    /// 蜂窝下差是常态）。不可用时链路挂起、发件箱计时冻结；恢复时对仍在的连接立即验活（旧路径上的连接
    /// 常被中间设备静默丢弃），并按新网络的健康记录决定是否换接入点。怎么恢复由链路状态机决定，
    /// 这里只转告。
    pub async fn notify_network_change(&self, event: NetworkChangeEvent) -> Result<()> {
        self.runtime.report_network_change(event).await
    }

    /// 应用前后台状态（`lifecycle.set_app_state`）。进入后台拉长心跳、同步降配、健康簿落盘；
    /// 回到前台恢复心跳并立即验活当前连接，停在退避里的链路立即重试，同时做一次前台收敛。
    ///
    /// 进后台即托管的平台（iOS）上，进后台的这一次调用等托管交接收尾才返回（交接每一步都有时限，
    /// 合计约 3.5 秒）：平台包据此恰好持有这么久的后台执行。其它平台立即返回。
    pub async fn set_app_state(&self, state: HeartbeatAppState) -> Result<()> {
        self.runtime.update_app_state(state).await
    }

    /// 平台在后台给的一小段 CPU 时间（`lifecycle.wake`，Android 的 while-idle 闹钟）。后台心跳到期就
    /// 立即验活当前连接、等 PONG；还没到期不发包；链路不在时像推送唤醒那样连上并补同步。最晚
    /// `budget_ms`（不超过 30000）用完时答复：`online` 是答复时链路是否在线并补完同步，
    /// `next_wake_in_ms` 是离下一拍心跳还有多久（上次收发 + 当前后台间隔 − 现在），平台按它定下一次
    /// 闹钟。前台、托管的平台（iOS）、没有可用的会话时立即答复，`next_wake_in_ms` 为空，平台停掉闹钟。
    pub async fn wake(&self, budget_ms: u32) -> Result<WakeResult> {
        Ok(self.runtime.wake_link(budget_ms).await)
    }

    /// 平台报后台触达的事实（`lifecycle.report_reach_facts`：常驻开关、常驻服务在不在跑、省电），答复
    /// 此刻的触达计划：档位、要不要保留常驻服务、要不要排周期补拉。没带的事实保持上次的值。立即答复，
    /// 不联网，登录前也能调。平台在启动、前后台切换、服务起停、省电变化、周期任务到点时调，照计划起停
    /// 服务与任务，不改用户的开关。
    pub fn report_reach_facts(&self, facts: ReachFacts) -> ReachPlan {
        self.runtime.report_reach_facts(facts)
    }

    /// 触达诊断（`diagnostics.reach`）：平台带上只有它读得到的设备事实（通知权限、电池豁免、后台受限、
    /// 厂商自启动页、待机桶、上次退出原因），答复排好序的检查清单、档位、本进程的三项提醒统计和一份
    /// 已脱敏的报告。只读内存，不联网，登录前也能调（那时没有推送和链路两项）。没带的事实不出对应的项。
    pub async fn diagnose_reach(&self, request: ReachDiagnosisRequest) -> ReachDiagnosis {
        self.runtime.diagnose_reach(request).await
    }

    /// 更新 NAT 空闲超时探测结果。传入 `None` 表示清除探测值。
    pub async fn set_heartbeat_nat_timeout(&self, timeout: Option<Duration>) -> Result<()> {
        self.runtime.update_heartbeat_nat_timeout(timeout).await
    }

    /// 当前实际心跳间隔；未连接时返回 `None`。
    pub async fn heartbeat_effective_interval(&self) -> Result<Option<Duration>> {
        self.runtime.link_heartbeat_interval().await
    }

    /// 服务端时钟的估计，从长连接下行帧的服务端时间戳得来（见 [`crate::runtime::link::server_clock::ServerClock`]）。
    ///
    /// 服务端签发的时刻（截止时间、倒计时的终点、冷却结束的时刻）是服务端时钟上的值：宿主拿它们和
    /// 「本机时间 + `offset_ms`」比，而不是和本机时间比，设备时钟快了慢了都不会提前或推迟到点。
    /// 没有会话、或本次会话还没收到服务端的载荷帧时 `estimated` 为 false、`offset_ms` 为 0；宿主此时
    /// 沿用自己上一次拿到的估计，没有就用本机时钟。
    pub async fn server_clock(&self) -> ServerClockEstimate {
        self.runtime.read_server_clock().await
    }
}

/// 这台设备在 CONNECT 里报的平台（`web`、`pc`、`ios`、`android`、`harmonyos`）。
///
/// IM SDK 等上层 SDK 在宿主没给平台时用它填 `x-flare-platform`，HTTP 门禁与 CONNECT 门禁就按同一个
/// 平台判定。
pub fn connect_platform() -> String {
    crate::runtime::assembler::connect_platform()
}

use crate::domain::SdkState;
use std::sync::Arc;

impl IMClient {
    /// 读取 SDK 当前连接状态快照（FSM 驱动）。
    ///
    /// 锁竞争或引擎暂时被连接/重连流程取出时，返回句柄级状态快照。
    pub fn state(&self) -> SdkState {
        self.runtime.state()
    }

    /// 当前 IM 连接使用的 access token（与 WebSocket 鉴权一致）。
    pub async fn access_token(&self) -> Option<String> {
        self.runtime.access_token().await
    }

    /// Refresh Core HTTP (media/presence/capabilities) with the IM bearer.
    /// A host-owned BFF bearer has a separate purpose and must remain untouched.
    pub async fn sync_core_http_context(&self, app_id: Option<&str>) -> Result<()> {
        self.runtime.sync_core_http_context(app_id).await
    }

    /// 安装宿主托管令牌的续期回调：重连被网关按鉴权拒绝时，核心向宿主要一枚新的连接令牌。
    ///
    /// SDK 托管形态（配了 `auth`）不需要它，核心自己会向 Core API 换。
    /// 登录时重建会话也会保留它；传 `None` 卸下。
    pub async fn set_connect_token_refresher(
        &self,
        refresher: Option<Arc<dyn crate::domain::ConnectTokenRefresher>>,
    ) {
        self.runtime.set_connect_token_refresher(refresher).await
    }

    /// 更新 access token 并同步到共享 HTTP 上下文（token 刷新后调用）。
    pub async fn update_access_token(
        &self,
        access_token: impl Into<String>,
        app_id: Option<&str>,
    ) -> Result<()> {
        self.runtime.update_access_token(access_token, app_id).await
    }

    /// An external refresh producer may update only the exact Core session and
    /// token it previously bound. No token family is inferred from JWT contents.
    pub async fn update_access_token_for_session(
        &self,
        token: String,
        expected_user: &str,
        expected_app: &str,
        expected_generation: u64,
        expected_token_fingerprint: [u8; 32],
    ) -> Result<()> {
        self.runtime
            .update_access_token_for_session(
                token,
                expected_user,
                expected_app,
                expected_generation,
                expected_token_fingerprint,
            )
            .await
    }

    /// Generic HTTP over namespace service routes (host handle: may register routes and interceptors).
    pub async fn service_http(&self) -> Result<crate::domain::config::port::ServiceHttp> {
        self.runtime.service_http().await
    }

    /// Obtain the service handle while synchronously composing a newly built client.
    /// Use `service_http` to obtain the current handle during asynchronous lifecycle changes.
    pub fn service_http_snapshot(&self) -> Result<crate::domain::config::port::ServiceHttp> {
        self.runtime.service_http_snapshot()
    }

    /// IM 链路是否在线。账号的本地能力是否可用由 [`Self::session_active_sync`] 报告。
    pub async fn is_connected(&self) -> bool {
        self.runtime.is_connected().await
    }
}
