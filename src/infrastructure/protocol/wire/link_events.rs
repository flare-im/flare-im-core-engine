//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::SdkState;
use crate::domain::link::event::{
    ActionRequiredReason, ConnectionPhase, ConnectionStatus, LinkQuality, SwitchReason,
};
use crate::domain::link::model::{
    ReachCheck, ReachDiagnosis, ReachDiagnosisRequest, ReachFacts, ReachLevel, ReachPlan,
    WakeRequest, WakeResult,
};

/// 对外阶段（`connection://status` 的 `phase`）。取值与 Kit `ConnectionNotice` 契约一致。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConnectionPhase", rename_all = "camelCase")]
#[schemars(rename = "ConnectionPhase")]
enum ConnectionPhaseWire {
    Idle,
    Connecting,
    Syncing,
    Online,
    Switching,
    Reconnecting,
    WaitingForNetwork,
    ServiceUnavailable,
    ActionRequired,
}

/// 在线时的链路质量。两种取值都不显示横幅（「网络较差」只在诊断页出现）。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "LinkQuality", rename_all = "camelCase")]
#[schemars(rename = "LinkQuality")]
enum LinkQualityWire {
    Good,
    Poor,
}

/// `actionRequired` 的原因：链路停下，只能由用户动作恢复。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ActionRequiredReason", rename_all = "camelCase")]
#[schemars(rename = "ActionRequiredReason")]
enum ActionRequiredReasonWire {
    /// 被结束会话的踢线（同平台新设备登录）。
    Kicked,
    /// 令牌被拒且续期一次后仍被拒，或拿不到新令牌。
    Expired,
    /// 服务端要求升级（`UPGRADE_REQUIRED` / 协议版本不被支持）。
    UpgradeRequired,
    /// 所属应用已停用或正在删除。
    AppUnavailable,
}

/// `connection://status.reason` 中 `switching` 的原因。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "SwitchReason", rename_all = "camelCase")]
#[schemars(rename = "SwitchReason")]
enum SwitchReasonWire {
    /// 服务端计划性关闭（排空、停机、再均衡）。
    Drain,
    /// 宿主刷新地址或主动请求重连。
    Manual,
    /// 在线的连接失败了（心跳判死、对端关闭、读写出错），立即开的那一轮。
    Failure,
}

/// `connection://status` 的载荷，也是 `connection.get_status` 的返回值。
///
/// 除直连配置的版本号外，没有值的字段为 `null`。宿主每收到一个事件就整体替换状态。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConnectionStatus", rename_all = "camelCase")]
#[schemars(rename = "ConnectionStatus")]
struct ConnectionStatusWire {
    pub phase: ConnectionPhase,
    /// 只在 `online` 有值。
    pub quality: Option<LinkQuality>,
    /// `quic` / `ws`。
    pub protocol: Option<String>,
    /// Generation of the host-selected address group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_revision: Option<u32>,
    /// 最近的心跳往返（没有样本时为握手耗时）。
    pub rtt_ms: Option<u32>,
    /// 本次恢复中的第几轮尝试（上线后归零）。
    pub attempt: u32,
    /// 下一轮尝试的时刻：设备时钟的 Unix 毫秒（不是服务端时钟、不是相对延迟）。
    pub next_retry_at: Option<i64>,
    /// `actionRequired`：`kicked` / `expired` / `upgradeRequired` / `appUnavailable`；
    /// `switching`：换连接的原因（`drain` / `manual` / `failure`）。
    /// `reconnecting`：`transportUnavailable`；`serviceUnavailable`：`overloaded` 或 `unavailable`。
    pub reason: Option<String>,
    /// 端点来自开发模式配置：Kit 在任何阶段都显示「开发模式」角标。
    pub development_mode: bool,
}

/// A short span of CPU time the platform got in the background (an Android alarm).
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "WakeRequest", rename_all = "camelCase", deny_unknown_fields)]
struct WakeRequestWire {
    /// How long the platform holds the device awake, in milliseconds; the engine uses at most
    /// 30000 of it.
    pub budget_ms: u32,
}

/// What a wake found, and when the platform should wake the engine again.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "WakeResult", rename_all = "camelCase")]
struct WakeResultWire {
    /// The link is connected and synced when the answer is given.
    pub online: bool,
    /// Milliseconds until the link's next heartbeat is due. Absent when the platform need not
    /// wake the engine: the app is in the foreground, the platform hands the link to the push
    /// channel in the background (iOS), or there is no usable session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_wake_in_ms: Option<u64>,
}

/// Facts the platform reports about keeping the app reachable in the background. A field left
/// out keeps its last reported value; each starts as `false`.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ReachFacts", rename_all = "camelCase", deny_unknown_fields)]
struct ReachFactsWire {
    /// The user's switch for the resident background service is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_switch: Option<bool>,
    /// The resident background service is running now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_running: Option<bool>,
    /// The system power saver is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_saver: Option<bool>,
}

/// Who alerts the user to a new message while the app is in the background. Platforms treat a
/// value they do not know as `foreground`.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ReachLevel", rename_all = "camelCase")]
#[schemars(rename = "ReachLevel")]
enum ReachLevelWire {
    /// The system push channel.
    Push,
    /// The link the app keeps open.
    Link,
    /// A periodic background task catches up and alerts then.
    Periodic,
    /// Nobody: notifications are off, so only the open app shows what is new.
    Foreground,
}

/// What the platform should do to keep the app reachable in the background.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ReachPlan", rename_all = "camelCase")]
struct ReachPlanWire {
    /// Who alerts the user to a new message in the background.
    pub level: ReachLevel,
    /// Keep the resident background service running (start it again if the system refused or
    /// killed it).
    pub background_link: bool,
    /// Schedule the periodic background task that catches up.
    pub periodic_catch_up: bool,
}

/// Device facts only the platform can read, sent with `diagnostics.reach`. Every field is
/// optional: a check whose fact is missing is left out. Unknown fields and values outside a
/// field's set are refused.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "ReachDiagnosisRequest",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct ReachDiagnosisRequestWire {
    /// Whether the user allows notifications: `granted`, `denied`, `notDetermined` or
    /// `unsupported`. Desktop and web rely on it; on a phone the engine's own permission decides
    /// and this only tells a user never asked from one who refused.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "notification_permission"
    )]
    pub notification_permission: Option<String>,
    /// The app is exempt from battery optimization (Android).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_exempt: Option<bool>,
    /// The system restricts the app in the background (Android).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_restricted: Option<bool>,
    /// The device has a vendor auto-start settings page (Android).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_start_settings: Option<bool>,
    /// The app standby bucket (Android): `active`, `workingSet`, `frequent`, `rare` or
    /// `restricted`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "standby_bucket"
    )]
    pub standby_bucket: Option<String>,
    /// Why the system last ended the app's process (Android): `userRequested` (a force stop or
    /// a swipe from recents), `lowMemory` or `other`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "last_exit"
    )]
    pub last_exit: Option<String>,
    /// When that happened, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit_at_ms: Option<u64>,
}

/// An optional string whose values are a fixed set: anything else is refused.
fn one_of<'de, D: Deserializer<'de>>(
    deserializer: D,
    allowed: &[&str],
) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    match value {
        Some(value) if !allowed.contains(&value.as_str()) => Err(serde::de::Error::custom(
            format!("unknown value `{value}`, expected one of {allowed:?}"),
        )),
        value => Ok(value),
    }
}

fn notification_permission<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, &["granted", "denied", "notDetermined", "unsupported"])
}

fn standby_bucket<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(
        d,
        &["active", "workingSet", "frequent", "rare", "restricted"],
    )
}

fn last_exit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    one_of(d, &["userRequested", "lowMemory", "other"])
}

/// One row of the reach diagnosis. Hosts and kits skip a row whose `id` or `status` they do not
/// know, and draw no button for an `action` they do not know.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ReachCheck", rename_all = "camelCase")]
struct ReachCheckWire {
    /// What was checked: `notifications`, `push`, `residentLink`, `batteryOptimization`,
    /// `standbyBucket`, `lastExit`, `autoStart` or `link`.
    pub id: String,
    /// `ok`, `advice`, `warn` or `fail`.
    pub status: String,
    /// What was found. `push`: `ready`, `notEnabled`, `unavailable` or `pending`.
    /// `residentLink`: `running`, `pausedForPowerSaver`, `notNeeded`, `forbidden`, `off` or
    /// `notRunning`. `batteryOptimization`: `restricted`, `exempt` or `optimized`.
    /// `standbyBucket`: the bucket. `lastExit`: `userRequested` or `lowMemory`. `link`: the
    /// `connection://status` phase. Absent for `notifications` and `autoStart`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// What the host can do about it: `requestNotificationPermission`,
    /// `openNotificationSettings`, `requestBatteryExemption`, `openBatterySettings`,
    /// `openAutoStartSettings`, `enableResidentLink` or `openConnectionDiagnostics`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

/// How well the app can alert the user to new messages in the background, judged from what the
/// engine and the platform know.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ReachDiagnosis", rename_all = "camelCase")]
struct ReachDiagnosisWire {
    /// The worst status among the checks (`ok`, `advice`, `warn` or `fail`); `ok` when there
    /// is none.
    pub status: String,
    /// Who alerts the user to a new message in the background.
    pub level: ReachLevel,
    /// The checks, worst first (`fail`, `warn`, `advice`, `ok`), then in a fixed order.
    pub checks: Vec<ReachCheck>,
    /// When the engine last showed a system notification since the process started (Unix
    /// milliseconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_alert_at_ms: Option<u64>,
    /// When the platform last handed the engine a remote push since the process started (Unix
    /// milliseconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_remote_push_at_ms: Option<u64>,
    /// How many alerts background catch-up showed since the process started.
    pub catch_up_alerts: u32,
    /// A redacted report for support, as compact JSON (`schema` `flare.reach-diagnosis/v1`, at
    /// most 4 KiB): only enums, flags, counts, millisecond times and push channel names. The
    /// host copies it as is.
    pub report: String,
}

model_wire!(ConnectionPhase, ConnectionPhaseWire);
model_wire!(LinkQuality, LinkQualityWire);
model_wire!(ActionRequiredReason, ActionRequiredReasonWire);
model_wire!(SwitchReason, SwitchReasonWire);
model_wire!(ConnectionStatus, ConnectionStatusWire);
model_wire!(WakeRequest, WakeRequestWire);
model_wire!(WakeResult, WakeResultWire);
model_wire!(ReachFacts, ReachFactsWire);
model_wire!(ReachLevel, ReachLevelWire);
model_wire!(ReachPlan, ReachPlanWire);
model_wire!(ReachDiagnosisRequest, ReachDiagnosisRequestWire);
model_wire!(ReachCheck, ReachCheckWire);
model_wire!(ReachDiagnosis, ReachDiagnosisWire);
