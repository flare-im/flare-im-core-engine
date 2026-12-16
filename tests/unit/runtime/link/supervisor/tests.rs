//! 链路状态机单测：用假驱动（脚本化的建连结果）驱动真实的选路与健康簿（开发模式双接入点）。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flare_im_transport::client::link::{
    AttemptFailure, AttemptReport, CloseKind, ConnectAckMetadata, ConnectFailure, ConnectReport,
    DisconnectReason, ServerClose, ServerRejection,
};
use flare_im_transport::config_types::TransportProtocol;
use flare_im_transport::error::ErrorCode;

use super::super::failover::CONNECTION_BACKOFF;
use super::connect::connect_error;
use super::*;
use crate::domain::link::model::OpenRequest;
use crate::events::{EventBus, SdkEventKind};
use crate::runtime::link::{ConnectionPhase, LinkFuture, LinkQuality, LinkUp, boxed};

type OpenResult = std::result::Result<ConnectReport, ConnectFailure>;

#[derive(Default)]
struct Script {
    /// 每个接入点依次返回的建连结果；没有脚本时成功。
    opens: VecDeque<OpenResult>,
    opened: Vec<(String, u64, String)>,
    link_ups: Vec<LinkUp>,
    link_downs: usize,
    probes: usize,
    /// 发件箱收到的暂停与恢复，按到达顺序：最后一条决定它现在是否在派发。
    outbox: Vec<&'static str>,
    /// 非空时 `link_up` 要等到许可才往下走（模拟它排在别的事件之后）。
    link_up_gate: Option<Arc<tokio::sync::Semaphore>>,
    /// 为真时所有建连都失败（不看脚本）。
    unreachable: bool,
    /// 每次建连请求带的前后台。
    opened_foreground: Vec<bool>,
    /// 每次建连请求带的设备状态（进 CONNECT 的那个）。
    opened_states: Vec<DeviceLinkState>,
    /// 上报过的设备状态，按调用顺序。
    reports: Vec<DeviceLinkState>,
    /// 每次上报带的心跳间隔，与 `reports` 一一对应。
    report_intervals: Vec<Option<Duration>>,
    /// 每次建连请求的目标（协议、交错间隔、心跳节奏）。
    targets: Vec<LinkTarget>,
    /// 关连接的方式，按调用顺序：`close` 或 `parked`。
    closes: Vec<&'static str>,
    hand_overs: usize,
    /// 非空时托管交接要等到许可才返回（模拟冲刷与等应答的那段时间）。
    hand_over_gate: Option<Arc<tokio::sync::Semaphore>>,
}

#[derive(Clone, Default)]
struct FakeDriver(Arc<Mutex<Script>>);

impl FakeDriver {
    fn script(&self, results: impl IntoIterator<Item = OpenResult>) {
        self.0.lock().unwrap().opens.extend(results);
    }

    fn opened(&self) -> Vec<(String, u64, String)> {
        self.0.lock().unwrap().opened.clone()
    }

    fn link_ups(&self) -> Vec<LinkUp> {
        self.0.lock().unwrap().link_ups.clone()
    }

    fn link_downs(&self) -> usize {
        self.0.lock().unwrap().link_downs
    }

    fn probes(&self) -> usize {
        self.0.lock().unwrap().probes
    }

    fn outbox_running(&self) -> bool {
        self.0.lock().unwrap().outbox.last() == Some(&"resume")
    }

    fn hold_link_up(&self) -> Arc<tokio::sync::Semaphore> {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        self.0.lock().unwrap().link_up_gate = Some(gate.clone());
        gate
    }

    fn set_unreachable(&self, unreachable: bool) {
        self.0.lock().unwrap().unreachable = unreachable;
    }

    fn opened_foreground(&self) -> Vec<bool> {
        self.0.lock().unwrap().opened_foreground.clone()
    }

    fn opened_states(&self) -> Vec<DeviceLinkState> {
        self.0.lock().unwrap().opened_states.clone()
    }

    fn reports(&self) -> Vec<DeviceLinkState> {
        self.0.lock().unwrap().reports.clone()
    }

    fn report_intervals(&self) -> Vec<Option<Duration>> {
        self.0.lock().unwrap().report_intervals.clone()
    }

    fn targets(&self) -> Vec<LinkTarget> {
        self.0.lock().unwrap().targets.clone()
    }

    fn closes(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().closes.clone()
    }

    fn hand_overs(&self) -> usize {
        self.0.lock().unwrap().hand_overs
    }

    fn hold_hand_over(&self) -> Arc<tokio::sync::Semaphore> {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        self.0.lock().unwrap().hand_over_gate = Some(gate.clone());
        gate
    }
}

fn ok_report() -> ConnectReport {
    ConnectReport {
        protocol: TransportProtocol::WebSocket,
        handshake: Duration::from_millis(40),
        elapsed: Duration::from_millis(40),
        ack: ConnectAckMetadata {
            server_time_ms: Some(1_700_000_000_000),
            ..ConnectAckMetadata::default()
        },
        failed: vec![],
        cancelled: vec![],
    }
}

fn unreachable() -> ConnectFailure {
    ConnectFailure {
        attempts: vec![AttemptReport {
            protocol: TransportProtocol::WebSocket,
            elapsed: Duration::from_millis(5),
            failure: AttemptFailure::Unreachable {
                detail: "refused".into(),
            },
        }],
        skipped: vec![],
        elapsed: Duration::from_millis(5),
    }
}

fn rejected(code: ErrorCode, reason: &str, retry_after_ms: Option<u64>) -> ConnectFailure {
    ConnectFailure {
        attempts: vec![AttemptReport {
            protocol: TransportProtocol::WebSocket,
            elapsed: Duration::from_millis(5),
            failure: AttemptFailure::Rejected(ServerRejection {
                code,
                reason: reason.into(),
                retry_after_ms,
                min_build: None,
                release_hint: None,
            }),
        }],
        skipped: vec![],
        elapsed: Duration::from_millis(5),
    }
}

#[async_trait::async_trait]
impl LinkDriver for FakeDriver {
    async fn open(
        &self,
        request: OpenRequest,
    ) -> std::result::Result<ConnectReport, ConnectFailure> {
        let mut script = self.0.lock().unwrap();
        let url = request.target.protocols[0].1.clone();
        script
            .opened
            .push((url, request.epoch, request.token.clone()));
        script.opened_foreground.push(request.foreground);
        script.opened_states.push(request.device_state);
        script.targets.push(request.target.clone());
        if script.unreachable {
            return Err(unreachable());
        }
        script.opens.pop_front().unwrap_or_else(|| Ok(ok_report()))
    }

    async fn close(&self) {
        self.0.lock().unwrap().closes.push("close");
    }

    async fn close_parked(&self) {
        self.0.lock().unwrap().closes.push("parked");
    }

    fn report_device_state(&self, state: DeviceLinkState, heartbeat_interval: Option<Duration>) {
        let mut script = self.0.lock().unwrap();
        script.reports.push(state);
        script.report_intervals.push(heartbeat_interval);
    }

    async fn hand_over(&self, _heartbeat_interval: Option<Duration>) -> bool {
        let gate = {
            let mut script = self.0.lock().unwrap();
            script.hand_overs += 1;
            script.hand_over_gate.clone()
        };
        if let Some(gate) = gate {
            let _ = gate.acquire().await;
        }
        true
    }

    fn probe(&self) {
        self.0.lock().unwrap().probes += 1;
    }

    async fn heartbeat_round_trip(&self) -> Option<Duration> {
        None
    }

    async fn resume_outbox(&self) {
        self.0.lock().unwrap().outbox.push("resume");
    }

    async fn link_up(&self, up: LinkUp) -> LinkFuture<()> {
        let gate = self.0.lock().unwrap().link_up_gate.clone();
        if let Some(gate) = gate {
            let _ = gate.acquire().await;
        }
        let mut script = self.0.lock().unwrap();
        script.link_ups.push(up);
        if up == LinkUp::Resumed {
            script.outbox.push("resume");
        }
        boxed(async {})
    }

    async fn link_down(&self) {
        let mut script = self.0.lock().unwrap();
        script.link_downs += 1;
        script.outbox.push("pause");
    }

    async fn stop(&self) {}

    fn last_activity_ms(&self) -> i64 {
        0
    }

    fn observe_server_time(&self, _server_time_ms: u64) {}
}

/// 令牌来源：给出 `token`；被拒后按 `renewals` 依次给新令牌。
struct Tokens {
    token: String,
    renewals: Mutex<VecDeque<ConnectToken>>,
    renew_calls: Mutex<Vec<String>>,
}

impl Tokens {
    fn new(token: &str, renewals: impl IntoIterator<Item = Option<String>>) -> Arc<Self> {
        Self::renewing(
            token,
            renewals
                .into_iter()
                .map(|renewal| renewal.map_or(ConnectToken::Unavailable, ConnectToken::Ready)),
        )
    }

    fn renewing(token: &str, renewals: impl IntoIterator<Item = ConnectToken>) -> Arc<Self> {
        Arc::new(Self {
            token: token.into(),
            renewals: Mutex::new(renewals.into_iter().collect()),
            renew_calls: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait::async_trait]
impl LinkTokenSource for Tokens {
    async fn token_for_connect(&self) -> ConnectToken {
        ConnectToken::Ready(self.token.clone())
    }

    async fn renew_after_rejection(&self, rejected: &str) -> ConnectToken {
        self.renew_calls.lock().unwrap().push(rejected.to_owned());
        self.renewals
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(ConnectToken::Unavailable)
    }
}

struct Harness {
    driver: FakeDriver,
    link: LinkHandle,
    bus: EventBus,
    rx: crate::events::EventReceiver,
    /// 状态机读的那份设备可达状态：测试用它接上、卸下后台展示方。
    reach: Arc<DeviceReach>,
    /// 发件箱在链路断开期间有消息入队时的通知（测试替发件箱发）。
    outbox: Arc<Notify>,
}

fn reach_on(platform: &str) -> Arc<DeviceReach> {
    Arc::new(DeviceReach::new(ReachProfile::for_platform(platform)))
}

fn harness() -> Harness {
    harness_on("pc")
}

/// `platform`：CONNECT 里报的平台，决定进后台后链路的做法。
fn harness_on(platform: &str) -> Harness {
    let driver = FakeDriver::default();
    let bus = EventBus::new();
    let rx = bus.subscribe_filter(SdkEventKind::Connection);
    let access = Arc::new(ConnectionRuntime::new(
        Some(CoreEndpoints {
            base_url: "https://fixture.example".into(),
            websocket_url: "wss://fixture.example/ws".into(),
            quic_url: None,
            media_base_url: None,
            service_base_urls: Default::default(),
        }),
        false,
    ));
    let reach = reach_on(platform);
    let outbox = Arc::new(Notify::new());
    let link = LinkHandle::spawn(
        Arc::new(driver.clone()),
        access,
        bus.clone(),
        true,
        reach.clone(),
        outbox.clone(),
    );
    Harness {
        driver,
        link,
        bus,
        rx,
        reach,
        outbox,
    }
}

impl Harness {
    /// 等到出现某个对外阶段（最多 `within`），返回那次的状态。
    async fn wait_phase(&mut self, phase: ConnectionPhase, within: Duration) -> ConnectionStatus {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let event = tokio::time::timeout(remaining, self.rx.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "no {phase:?} within {within:?}; last status {:?}",
                        self.link.status()
                    )
                })
                .expect("bus open");
            if let SdkEvent::Connection(ConnectionEvent::Status(status)) = event
                && status.phase == phase
            {
                return status;
            }
        }
    }

    /// 等到 `link_up` 被调用过至少 `count` 次。
    async fn wait_link_ups(&self, count: usize, within: Duration) {
        let deadline = tokio::time::Instant::now() + within;
        while self.driver.link_ups().len() < count {
            assert!(
                tokio::time::Instant::now() < deadline,
                "link_up called {} times, wanted {count}; status {:?}",
                self.driver.link_ups().len(),
                self.link.status()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// 等到出现满足条件的对外状态（最多 `within`），返回那次的状态。
    async fn wait_status(
        &mut self,
        what: &str,
        within: Duration,
        accept: impl Fn(&ConnectionStatus) -> bool,
    ) -> ConnectionStatus {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let event = tokio::time::timeout(remaining, self.rx.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "no {what} within {within:?}; last status {:?}",
                        self.link.status()
                    )
                })
                .expect("bus open");
            if let SdkEvent::Connection(ConnectionEvent::Status(status)) = event
                && accept(&status)
            {
                return status;
            }
        }
    }

    /// 等到假驱动满足条件（最多 `within`）。
    async fn wait_driver(&self, what: &str, within: Duration, met: impl Fn(&FakeDriver) -> bool) {
        let deadline = tokio::time::Instant::now() + within;
        while !met(&self.driver) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{what} did not happen; status {:?}",
                self.link.status()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// 接上或卸下后台展示方，并像引擎那样告知状态机。
    async fn set_background_presenter(&self, attached: bool) {
        self.reach.set_background_presenter(attached);
        self.link.device_state_changed().await;
    }

    fn lose(&self, epoch: u64, reason: DisconnectReason) {
        self.link.signals().send(LinkSignal::Lost { epoch, reason });
    }

    fn current_epoch(&self) -> u64 {
        self.link.signals().epoch().current()
    }
}

const SHORT: Duration = Duration::from_secs(3);

#[path = "tests/alarm.rs"]
mod alarm;
#[path = "tests/heartbeat.rs"]
mod heartbeat;
#[path = "tests/network.rs"]
mod network;
#[path = "tests/parking.rs"]
mod parking;
#[path = "tests/recovery.rs"]
mod recovery;
#[path = "tests/wake.rs"]
mod wake;

#[tokio::test]
async fn start_goes_online_with_the_host_endpoint() {
    let mut h = harness();
    let tokens = Tokens::new("t1", []);
    h.link.start("alice", tokens).await.expect("online");
    let online = h.wait_phase(ConnectionPhase::Online, SHORT).await;
    assert_eq!(online.endpoint_revision, Some(1));
    assert_eq!(online.protocol.as_deref(), Some("ws"));
    assert_eq!(h.driver.link_ups(), vec![LinkUp::First]);
    assert_eq!(h.link.sdk_state(), SdkState::Ready);
    let _ = &h.bus;
}

/// 过载：服务端明确的故障，对外 serviceUnavailable；同一个接入点等服务端给的窗口再试，不换入口。
#[tokio::test]
async fn overload_waits_before_retrying_the_endpoint() {
    let mut h = harness();
    h.driver.script([Err(rejected(
        ErrorCode::Overloaded,
        "OVERLOADED",
        Some(600),
    ))]);
    h.link
        .start("alice", Tokens::new("t1", []))
        .await
        .expect("过载时链路保留会话、原地等，登录照常成功");
    let refused = h
        .wait_phase(ConnectionPhase::ServiceUnavailable, SHORT)
        .await;
    assert_eq!(refused.reason.as_deref(), Some("overloaded"));
    assert_eq!(refused.attempt, 1);
    let wait = refused.next_retry_at.unwrap() - now_ms();
    assert!(
        wait >= 500,
        "the server's 600 ms wait is honoured: {wait} ms"
    );
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    let opened = h.driver.opened();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[0].0, opened[1].0, "过载后原地重试同一个接入点");
}

/// 网关明确答「服务暂时不可用」（不是排空关闭）：对外 serviceUnavailable、reason=unavailable。
#[tokio::test]
async fn a_service_unavailable_rejection_reports_service_unavailable() {
    let mut h = harness();
    h.driver.script([
        Err(rejected(
            ErrorCode::ServiceUnavailable,
            "SERVICE_UNAVAILABLE",
            None,
        )),
        Err(rejected(
            ErrorCode::ServiceUnavailable,
            "SERVICE_UNAVAILABLE",
            None,
        )),
    ]);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    let refused = h
        .wait_phase(ConnectionPhase::ServiceUnavailable, SHORT)
        .await;
    assert_eq!(refused.reason.as_deref(), Some("unavailable"));
    assert!(refused.next_retry_at.is_some());
}

/// 取令牌时网关答了错误（5xx）：服务端故障，对外 serviceUnavailable；没答复（断网）只算网络问题。
#[tokio::test]
async fn a_token_server_error_reports_service_unavailable_and_a_network_error_does_not() {
    let mut h = harness();
    let tokens = Tokens::renewing(
        "old",
        [ConnectToken::Unreachable(CoreSdkError::localized(
            crate::error::ErrorCode::ServiceUnavailable,
            "SERVICE_UNAVAILABLE",
        ))],
    );
    h.driver.script([Err(rejected(
        ErrorCode::TokenExpired,
        "TOKEN_EXPIRED",
        None,
    ))]);
    h.link.start("alice", tokens).await.unwrap();
    let refused = h
        .wait_phase(ConnectionPhase::ServiceUnavailable, SHORT)
        .await;
    assert_eq!(refused.reason.as_deref(), Some("unavailable"));

    let mut h = harness();
    let tokens = Tokens::renewing(
        "old",
        [ConnectToken::Unreachable(CoreSdkError::localized(
            crate::error::ErrorCode::NetworkUnreachable,
            "NETWORK_UNREACHABLE",
        ))],
    );
    h.driver.script([Err(rejected(
        ErrorCode::TokenExpired,
        "TOKEN_EXPIRED",
        None,
    ))]);
    h.link.start("alice", tokens).await.unwrap();
    let waiting = h.wait_phase(ConnectionPhase::Reconnecting, SHORT).await;
    assert_ne!(waiting.reason.as_deref(), Some("unavailable"));
}

/// 鉴权被拒：续期一次，换到不同令牌就用它重连；再被拒即终止（只能重新登录）。
#[tokio::test]
async fn auth_rejection_renews_once_then_terminates() {
    let mut h = harness();
    h.driver.script([
        Err(rejected(ErrorCode::TokenExpired, "TOKEN_EXPIRED", None)),
        Err(rejected(ErrorCode::TokenExpired, "TOKEN_EXPIRED", None)),
    ]);
    let tokens = Tokens::new("old", [Some("new".to_owned())]);
    let result = h.link.start("alice", tokens.clone()).await;
    assert!(result.is_err());
    let terminated = h.wait_phase(ConnectionPhase::ActionRequired, SHORT).await;
    assert_eq!(terminated.reason.as_deref(), Some("expired"));
    assert_eq!(*tokens.renew_calls.lock().unwrap(), vec!["old".to_owned()]);
    let used: Vec<String> = h
        .driver
        .opened()
        .into_iter()
        .map(|(_, _, token)| token)
        .collect();
    assert_eq!(used, vec!["old".to_owned(), "new".to_owned()]);

    // 终止后网络变化、立即重试都不会再连。
    h.link.network_changed(true, true).await;
    h.link.reconnect_now().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(h.driver.opened().len(), 2);
}

/// 续期请求没走通（网关暂不可用）不是会话失效：退避后再连，被拒时再续一次，换到就恢复在线。
#[tokio::test]
async fn unreachable_renewal_backs_off_instead_of_signing_out() {
    let mut h = harness();
    h.driver.script([
        Err(rejected(ErrorCode::TokenExpired, "TOKEN_EXPIRED", None)),
        Err(rejected(ErrorCode::TokenExpired, "TOKEN_EXPIRED", None)),
    ]);
    let tokens = Tokens::renewing(
        "old",
        [
            ConnectToken::Unreachable(CoreSdkError::localized(
                crate::error::ErrorCode::ServiceUnavailable,
                "SERVICE_UNAVAILABLE",
            )),
            ConnectToken::Ready("new".to_owned()),
        ],
    );
    h.link
        .start("alice", tokens.clone())
        .await
        .expect("暂时续期失败时链路保留会话");
    h.wait_phase(ConnectionPhase::Online, Duration::from_secs(10))
        .await;
    assert_eq!(
        *tokens.renew_calls.lock().unwrap(),
        vec!["old".to_owned(), "old".to_owned()]
    );
    let used: Vec<String> = h
        .driver
        .opened()
        .into_iter()
        .map(|(_, _, token)| token)
        .collect();
    assert_eq!(used.last().map(String::as_str), Some("new"));
}

#[tokio::test]
async fn upgrade_required_and_session_ending_kicks_terminate() {
    let mut h = harness();
    h.driver.script([Err(rejected(
        ErrorCode::UpgradeRequired,
        "UPGRADE_REQUIRED",
        None,
    ))]);
    h.driver.script([Err(rejected(
        ErrorCode::UpgradeRequired,
        "UPGRADE_REQUIRED",
        None,
    ))]);
    let error = h
        .link
        .start("alice", Tokens::new("t1", []))
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(ErrorCode::UpgradeRequired));
    let status = h.wait_phase(ConnectionPhase::ActionRequired, SHORT).await;
    assert_eq!(status.reason.as_deref(), Some("upgradeRequired"));

    let mut h = harness();
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    h.lose(
        h.current_epoch(),
        DisconnectReason::Kicked {
            reason: "DEVICE_CONFLICT".into(),
            ends_session: true,
        },
    );
    let status = h.wait_phase(ConnectionPhase::ActionRequired, SHORT).await;
    assert_eq!(status.reason.as_deref(), Some("kicked"));
}

/// 在线连接被升级门槛拒绝（协商后的 UPGRADE_REQUIRED）：与建连时被拒一样终止并提示升级。
#[tokio::test]
async fn a_mid_session_upgrade_required_terminates_like_a_connect_rejection() {
    let mut h = harness();
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    h.lose(
        h.current_epoch(),
        DisconnectReason::Rejected(ServerRejection {
            code: ErrorCode::UpgradeRequired,
            reason: "UPGRADE_REQUIRED".into(),
            retry_after_ms: None,
            min_build: Some(30_201),
            release_hint: None,
        }),
    );
    let status = h.wait_phase(ConnectionPhase::ActionRequired, SHORT).await;
    assert_eq!(status.reason.as_deref(), Some("upgradeRequired"));
}

/// 所有接入点都连不上：退避（去相关抖动），连续两轮后进入 Recovering（serviceUnavailable）。
/// 连不上任何接入点（网络问题）：一直是 reconnecting、reason=transportUnavailable，轮数递增；
/// 不因为连续失败就报 serviceUnavailable。
#[tokio::test]
async fn exhausted_rounds_keep_reconnecting_with_a_growing_attempt() {
    let mut h = harness();
    h.driver
        .script((0..4).map(|_| Err(unreachable())).collect::<Vec<_>>());
    h.link
        .start("alice", Tokens::new("t1", []))
        .await
        .expect("连不上时链路保留会话、按退避重试，登录照常成功");
    let first = h.wait_phase(ConnectionPhase::Reconnecting, SHORT).await;
    assert_eq!(first.attempt, 1);
    assert_eq!(first.reason.as_deref(), Some("transportUnavailable"));
    let next = first.next_retry_at.unwrap() - now_ms();
    assert!(
        next <= i64::from(CONNECTION_BACKOFF.base_ms) * 3,
        "首次退避在 [base, 3·base]：{next} ms"
    );
    let second = h
        .wait_status("the second round", Duration::from_secs(5), |status| {
            status.phase != ConnectionPhase::Reconnecting
        })
        .await;
    assert_eq!(second.attempt, 2, "{second:?}");
    assert!(second.next_retry_at.is_none());
    let waiting = h
        .wait_phase(ConnectionPhase::Reconnecting, Duration::from_secs(5))
        .await;
    assert_eq!(waiting.attempt, 2);
    assert_eq!(waiting.reason.as_deref(), Some("transportUnavailable"));
    assert!(
        !h.link
            .status()
            .phase
            .eq(&ConnectionPhase::ServiceUnavailable),
        "transport failures never read as a server fault"
    );
}

/// 补同步的启动排在断网之后：发件箱不能被它恢复。网络回来就恢复。
#[tokio::test]
async fn a_late_link_up_does_not_resume_the_outbox_after_the_network_went_away() {
    let mut h = harness();
    let gate = h.driver.hold_link_up();
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Syncing, SHORT).await;

    h.link.network_changed(false, false).await;
    h.wait_phase(ConnectionPhase::WaitingForNetwork, SHORT)
        .await;
    gate.add_permits(16);
    h.wait_link_ups(1, SHORT).await;
    assert!(
        !h.driver.outbox_running(),
        "offline, the outbox stays paused: {:?}",
        h.driver.0.lock().unwrap().outbox
    );

    h.link.network_changed(true, false).await;
    h.wait_link_ups(2, Duration::from_secs(8)).await;
    assert_eq!(h.driver.link_ups().last(), Some(&LinkUp::Resumed));
    assert!(
        h.driver.outbox_running(),
        "the network is back: sending again"
    );
}

/// 网络回来、验活窗口还没过又断了：发件箱回来时已放开，再断网过了宽限才停，网络再回来再放开。
#[tokio::test]
async fn the_network_dropping_inside_the_probe_window_pauses_the_outbox_after_the_grace() {
    let mut h = harness();
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    h.link.network_changed(false, false).await;
    h.wait_phase(ConnectionPhase::WaitingForNetwork, SHORT)
        .await;

    h.link.network_changed(true, false).await;
    h.wait_link_ups(2, SHORT).await;
    assert!(h.driver.outbox_running());
    h.link.network_changed(false, false).await;
    h.wait_phase(ConnectionPhase::WaitingForNetwork, SHORT)
        .await;
    assert!(
        !h.driver.outbox_running(),
        "offline past the grace, the outbox is paused: {:?}",
        h.driver.0.lock().unwrap().outbox
    );

    h.link.network_changed(true, false).await;
    h.wait_link_ups(3, SHORT).await;
    assert!(
        h.driver.outbox_running(),
        "the network is back: sending again"
    );
    assert_eq!(h.driver.opened().len(), 1, "the same connection throughout");
}

/// 挂起时用户点了重试且真的连上了：设备仍报告没有网络，发件箱等网络回来。
#[tokio::test]
async fn connecting_while_the_device_reports_no_network_keeps_the_outbox_paused() {
    let mut h = harness();
    h.link.network_changed(false, false).await;
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::WaitingForNetwork, SHORT)
        .await;

    h.link.reconnect_now().await;
    h.wait_link_ups(1, SHORT).await;
    assert!(
        !h.driver.outbox_running(),
        "offline, the outbox stays paused: {:?}",
        h.driver.0.lock().unwrap().outbox
    );

    h.link.network_changed(true, false).await;
    h.wait_link_ups(2, Duration::from_secs(8)).await;
    assert!(
        h.driver.outbox_running(),
        "the network is back: sending again"
    );
}

/// 无网络过了宽限：挂起、暂停发件箱；网络回来且连接还在：验活，窗口内没判死就回到 good。
#[tokio::test]
async fn network_loss_suspends_and_recovery_probes_the_surviving_link() {
    let mut h = harness();
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    let opened = h.driver.opened().len();

    h.link.network_changed(false, false).await;
    h.wait_phase(ConnectionPhase::WaitingForNetwork, SHORT)
        .await;
    assert_eq!(h.driver.link_downs(), 1);

    h.link.network_changed(true, false).await;
    let degraded = h.wait_phase(ConnectionPhase::Online, SHORT).await;
    assert_eq!(
        degraded.quality,
        Some(LinkQuality::Poor),
        "验活期间链路标为较差"
    );
    assert_eq!(h.driver.probes(), 1);
    let good = h
        .wait_phase(ConnectionPhase::Online, Duration::from_secs(8))
        .await;
    assert_eq!(good.quality, Some(LinkQuality::Good));
    assert_eq!(h.driver.opened().len(), opened, "验活通过不重建连接");
    assert_eq!(h.driver.link_ups().last(), Some(&LinkUp::Resumed));
}

#[tokio::test]
async fn stop_returns_to_idle_and_ignores_the_old_connection() {
    let mut h = harness();
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    let epoch = h.current_epoch();
    assert!(h.link.stop().await);
    h.wait_phase(ConnectionPhase::Idle, SHORT).await;
    let opened = h.driver.opened().len();
    let paused = h.driver.link_downs();
    h.lose(epoch, DisconnectReason::HeartbeatTimeout);
    h.link.reconnect_now().await;
    h.link.network_changed(false, true).await;
    h.link.network_changed(true, true).await;
    h.link.app_state(true).await;
    assert!(!h.link.stop().await);
    assert_eq!(h.driver.opened().len(), opened);
    assert_eq!(h.driver.link_downs(), paused);
    assert_eq!(h.link.status().phase, ConnectionPhase::Idle);

    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.wait_phase(ConnectionPhase::Online, SHORT).await;
    assert_eq!(h.driver.opened().len(), opened + 1);
    assert!(matches!(
        h.driver.link_ups().last(),
        Some(LinkUp::Reconnected {
            lost_at_ms: Some(_)
        })
    ));
}

/// 过载拒绝转成的错误带着网关给的等待时间（日志与最后一次错误里能看到；登录本身照常成功）。
#[test]
fn an_overload_rejection_carries_the_retry_wait() {
    let error = connect_error(&rejected(ErrorCode::Overloaded, "OVERLOADED", Some(600)));
    assert_eq!(error.code(), Some(ErrorCode::Overloaded));
    assert_eq!(crate::error::retry_after_ms(&error), Some(600));
    let other = connect_error(&rejected(
        ErrorCode::ServiceUnavailable,
        "SERVICE_UNAVAILABLE",
        Some(600),
    ));
    assert_eq!(crate::error::retry_after_ms(&other), None);
}

impl LinkSignals {
    /// 测试用：一个独立的信号通道与代数。
    pub fn channel(capacity: usize) -> (Self, mpsc::Receiver<LinkSignal>) {
        let (tx, rx) = mpsc::channel(capacity);
        (
            Self {
                tx,
                epoch: ConnectionEpoch::new(),
            },
            rx,
        )
    }
}
