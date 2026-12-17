//! Values shared by the link state machine and protocol adapters.

use std::time::Duration;

use flare_im_transport::client::link::DisconnectReason;
use flare_im_transport::config_types::TransportProtocol;

use crate::domain::config::CoreEndpoints;

#[derive(Debug, Clone)]
pub struct EndpointSnapshot {
    pub revision: u32,
    pub endpoints: CoreEndpoints,
}

/// A connection’s foreground and background heartbeat intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkHeartbeat {
    /// 前台心跳间隔（`intervalSec`）。
    pub interval: Duration,
    /// 多久收不到任何回应即判死（`timeoutSec`）。
    pub timeout: Duration,
    /// 后台心跳间隔（`backgroundIntervalSec`）：前后台切换时传输层按它换节奏。保留链路的手机上换成
    /// 这张网学到的值，不低于策略给的值。
    pub background_interval: Duration,
}

impl Default for LinkHeartbeat {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(30),
            timeout: Duration::from_secs(90),
            background_interval: Duration::from_secs(120),
        }
    }
}

/// 宿主给的链路参数（接入策略 `clientPolicy`）：心跳节奏与竞速间隔只用于下一条连接；
/// 允不允许后台常驻即时进触达计划。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkPolicy {
    pub heartbeat: LinkHeartbeat,
    /// 交错竞速间隔（`raceStaggerMs`）：第一个协议发起后等多久再发起下一个。
    pub race_stagger: Duration,
    /// 允许手机在后台保留常驻链路（`background.allowResidentLink`，缺省允许）。
    pub allow_resident_link: bool,
}

impl Default for LinkPolicy {
    fn default() -> Self {
        Self {
            heartbeat: LinkHeartbeat::default(),
            race_stagger: Duration::from_millis(300),
            allow_resident_link: true,
        }
    }
}

/// Facts the platform reports about keeping the app reachable in the background. A field left
/// out keeps its last reported value; each starts as `false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReachFacts {
    /// The user's switch for the resident background service is on.
    pub resident_switch: Option<bool>,
    /// The resident background service is running now.
    pub resident_running: Option<bool>,
    /// The system power saver is on.
    pub power_saver: Option<bool>,
}

/// Who alerts the user to a new message while the app is in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReachLevel {
    /// The system push channel.
    Push,
    /// The link the app keeps open.
    Link,
    /// Nothing in real time: a periodic background task catches up and alerts then.
    Periodic,
    /// Nobody: notifications are off, so only the open app shows new messages.
    Foreground,
}

/// What the platform should do to keep the app reachable in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachPlan {
    pub level: ReachLevel,
    /// Keep the resident background service running.
    pub background_link: bool,
    /// Schedule the periodic background task that catches up.
    pub periodic_catch_up: bool,
}

/// Everything the reach plan is decided from: the platform's, push's and policy's facts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReachInput {
    /// A phone system: a backgrounded process may be frozen or killed at any time.
    pub mobile: bool,
    /// The platform hands the link to push as soon as the app is backgrounded (iOS).
    pub parks: bool,
    /// The user allows notifications.
    pub notifications: bool,
    /// Push can alert this device: permission, a confirmed binding and a deliverable channel.
    pub push_ready: bool,
    pub resident_switch: bool,
    pub resident_running: bool,
    pub power_saver: bool,
    pub allow_resident_link: bool,
}

/// Device facts only the platform can read, sent with `diagnostics.reach`. Every field is
/// optional: a check whose fact is missing is left out. The string fields take only the values
/// their docs list (the wire refuses others).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReachDiagnosisRequest {
    /// `granted`, `denied`, `notDetermined` or `unsupported`.
    pub notification_permission: Option<String>,
    pub battery_exempt: Option<bool>,
    pub background_restricted: Option<bool>,
    /// The device has a vendor auto-start settings page.
    pub auto_start_settings: Option<bool>,
    /// `active`, `workingSet`, `frequent`, `rare` or `restricted`.
    pub standby_bucket: Option<String>,
    /// `userRequested`, `lowMemory` or `other`.
    pub last_exit: Option<String>,
    pub last_exit_at_ms: Option<u64>,
}

/// One row of the reach diagnosis. `id`, `status`, `value` and `action` are strings from fixed
/// sets, so a kit that does not know a new one skips it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachCheck {
    pub id: String,
    /// `ok`, `advice`, `warn` or `fail`.
    pub status: String,
    pub value: Option<String>,
    pub action: Option<String>,
}

/// How well the app can alert the user to new messages in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachDiagnosis {
    /// The first (worst) check's status; `ok` when there is none.
    pub status: String,
    pub level: ReachLevel,
    /// Worst first, then in a fixed order.
    pub checks: Vec<ReachCheck>,
    pub last_alert_at_ms: Option<u64>,
    pub last_remote_push_at_ms: Option<u64>,
    pub catch_up_alerts: u32,
    /// Redacted JSON for support (`flare.reach-diagnosis/v1`, at most 4 KiB).
    pub report: String,
}

/// What push knows about this device, for the reach diagnosis.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReachPush {
    /// The platform has given no OS push token yet.
    pub waiting_for_token: bool,
    /// This session's bindings the server confirmed: provider, and what the server last said
    /// about the channel delivering (`None`: it did not say, which counts as deliverable).
    pub bindings: Vec<(String, Option<bool>)>,
}

/// Everything the reach diagnosis is decided from.
#[derive(Debug, Clone, Copy)]
pub struct ReachDiagnosisInput<'a> {
    pub reach: ReachInput,
    pub push: &'a ReachPush,
    pub request: &'a ReachDiagnosisRequest,
    /// `idle` when there is no session.
    pub link: super::event::ConnectionPhase,
    pub now_ms: u64,
}

/// The decided checklist, with the plan it was judged against and the reach mode for the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachDiagnosisOutcome {
    pub plan: ReachPlan,
    pub checks: Vec<ReachCheck>,
    pub status: String,
    /// `selfHosted`, `external`, `hybrid`, `native` or `none`.
    pub mode: &'static str,
}

impl LinkPolicy {
    /// 心跳学习依赖的两条关系：判死超时 ≥ 2 × 前台间隔 > 0，后台间隔 ≥ 前台间隔。
    pub fn is_consistent(&self) -> bool {
        let heartbeat = self.heartbeat;
        !heartbeat.interval.is_zero()
            && heartbeat.timeout >= heartbeat.interval * 2
            && heartbeat.background_interval >= heartbeat.interval
    }
}

/// A short span of CPU time the platform got in the background (an Android alarm).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WakeRequest {
    /// How long the platform holds the device awake, in milliseconds; the engine uses at most
    /// 30000 of it.
    pub budget_ms: u32,
}

/// What a wake found, and when the platform should wake the engine again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WakeResult {
    /// The link is connected and synced when the answer is given.
    pub online: bool,
    /// Milliseconds until the link's next heartbeat is due. Absent when the platform need not
    /// wake the engine: the app is in the foreground, the platform hands the link to the push
    /// channel in the background (iOS), or there is no usable session.
    pub next_wake_in_ms: Option<u64>,
}

/// Transports available for one host-selected address group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkTarget {
    /// 协议优先序与各自入口（第一个立即发起，交错间隔后再发起下一个）。
    pub protocols: Vec<(TransportProtocol, String)>,
    pub stagger: Duration,
    /// 单次握手（传输 + TLS + CONNECT_ACK）时限。
    pub connect_timeout: Duration,
    /// 这条连接上一次即时验活等 PONG 的窗口，窗口内没有 PONG 即判死。
    pub probe_timeout: Duration,
    /// 这条连接的心跳节奏。
    pub heartbeat: LinkHeartbeat,
}

#[derive(Debug, Clone)]
pub struct OpenRequest {
    pub epoch: u64,
    pub user_id: String,
    pub token: String,
    pub target: LinkTarget,
    /// 新连接的心跳按当前前后台状态启动（后台心跳间隔更长），不必等宿主再报一次。
    pub foreground: bool,
    /// CONNECT 里带的初始设备状态（[`DeviceLinkState::Active`] / [`DeviceLinkState::Standby`] /
    /// [`DeviceLinkState::Deferred`]）：服务端从第一帧起就知道提示归谁，不必等连上之后的那次上报。
    pub device_state: DeviceLinkState,
}

/// 报给服务端的设备状态（`DEVICE_STATE`）：新消息的提示由这条链路负责，还是交给推送通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceLinkState {
    /// 前台：引擎在应用内提示。
    Active,
    /// 后台、链路保留，本进程自己提示（桌面、Web，或接上了后台展示方的手机）。服务端照常等送达确认。
    Standby,
    /// 后台、链路保留，但本进程提示不了用户（手机没有后台展示方）。消息照常从链路到达，提示由
    /// 服务端在路由时直接交给推送，不等送达确认；引擎这时也不确认。
    Deferred,
    /// 即将被系统挂起：服务端应答之后提示归推送通道，随后引擎关掉链路。
    Parking,
}

/// 一个会话里由本进程确认的送达（`ConversationAck`）：处理到的最大 seq，加上没有 seq、只能按
/// 服务端消息 ID 逐条确认的个人通知。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delivery {
    pub conversation_id: String,
    /// 0 表示这里只有按消息 ID 确认的条目。
    pub seq: u64,
    pub message_ids: Vec<String>,
}

impl Delivery {
    /// 并入同一会话的另一份：seq 取最大，消息 ID 合并去重。
    pub fn merge(&mut self, other: Delivery) {
        self.seq = self.seq.max(other.seq);
        for message_id in other.message_ids {
            if !self.message_ids.contains(&message_id) {
                self.message_ids.push(message_id);
            }
        }
    }
}

/// 连接送来的信号（监听器、采样任务）。带连接代数：旧连接的一律丢弃。
#[derive(Debug, Clone)]
pub enum LinkSignal {
    Lost {
        epoch: u64,
        reason: DisconnectReason,
    },
    RoundTrip {
        epoch: u64,
        rtt: Duration,
    },
    /// 应用在后台时这条连接的一次心跳得到了应答：心跳学习按它拉长后台间隔。
    Beat {
        epoch: u64,
    },
}
