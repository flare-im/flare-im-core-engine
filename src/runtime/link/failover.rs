//! 故障转移决策（§3.6）：纯函数，不做 I/O、不读时钟，随机数由调用方传入。
//!
//! 状态机（`LinkSupervisor`）只负责执行；「失败算不算入口的错」「下一步是立即换候选、原地等、
//! 退避还是终止」全部在这里决定，所以每一行决策表都能用确定的输入单测。

use std::time::Duration;

use flare_im_transport::client::link::{DisconnectReason, ServerRejection};
use flare_im_transport::error::ErrorCode;

use super::status::{ActionRequiredReason, LinkPhase};

/// 已上线的连接失败后立即开的那一轮最多推迟这么久：同一时刻断开的一批客户端不撞在同一毫秒重连。
pub const FIRST_ROUND_JITTER_MS: u64 = 300;
/// 立即开的那一轮至多这么久一次：连接刚恢复又断（闪断）就直接按退避等，免得一条时好时坏的线路
/// 每次断开都立即重连、把服务端打成重连风暴。
pub const IMMEDIATE_ROUND_MIN_INTERVAL_MS: i64 = 10_000;
/// 手机上应用在后台、链路断开之后，引擎最多自己再连这么多轮；用完就停下，等回到前台、网络恢复或
/// 显式的重连请求。后台没有界面在等，按退避一直空转只是耗电，而提示此时已由推送通道负责。
pub const BACKGROUND_RECONNECT_ROUNDS: u32 = 3;

/// 没有人在等的时候（应用在后台）还能不能自己再安排一轮。`background_rounds` 是后台里已经发起的
/// 轮数。前台不受限；后台也只有推送能接手提示的平台（`push_takes_over`，即手机）才受限：桌面与 Web
/// 没有推送，停止重连就等于收不到消息，所以照常按退避重连。
pub fn unattended_round_allowed(
    foreground: bool,
    push_takes_over: bool,
    background_rounds: u32,
) -> bool {
    foreground || !push_takes_over || background_rounds < BACKGROUND_RECONNECT_ROUNDS
}

/// 服务端拒绝 CONNECT 的处理方式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejectionKind {
    /// 过载：同一接入点等 `retry_after` 再试，不换入口、不计熔断（防止级联迁移）。
    Overloaded { retry_after_ms: Option<u64> },
    /// 令牌问题：续期一次后重连，不计熔断。
    Auth,
    /// 只能由用户动作恢复。
    Terminal(ActionRequiredReason),
    /// 服务端明确说暂时放不了行（`SERVICE_UNAVAILABLE`，不是握手中收到的计划性关闭）：这一轮结束，
    /// 对外 serviceUnavailable，按退避再试。
    Unavailable,
    /// 这一轮结束，按传输失败退避（含握手中收到的计划性关闭、认不出的拒绝）。
    Retry,
}

pub fn classify_rejection(rejection: &ServerRejection) -> RejectionKind {
    if rejection.is_overloaded() {
        return RejectionKind::Overloaded {
            retry_after_ms: rejection.retry_after_ms,
        };
    }
    match rejection.code {
        ErrorCode::UpgradeRequired | ErrorCode::ProtocolVersionMismatch => {
            RejectionKind::Terminal(ActionRequiredReason::UpgradeRequired)
        }
        ErrorCode::PermissionDenied => {
            RejectionKind::Terminal(ActionRequiredReason::AppUnavailable)
        }
        ErrorCode::AuthenticationFailed
        | ErrorCode::AuthenticationExpired
        | ErrorCode::AuthenticationInvalid
        | ErrorCode::AuthenticationRequired
        | ErrorCode::TokenInvalid
        | ErrorCode::TokenExpired => RejectionKind::Auth,
        ErrorCode::ServiceUnavailable if rejection.counts_against_access_point() => {
            RejectionKind::Unavailable
        }
        _ => RejectionKind::Retry,
    }
}

/// 一条已上线的连接为什么结束。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkLoss {
    /// 我方断开（主动断开、切换时关掉旧连接）：状态机自己发起的，不触发恢复。
    ClientRequested,
    /// 计入熔断的失败：心跳判死、对端关闭、读写出错。立即开一轮（带
    /// [`FIRST_ROUND_JITTER_MS`] 以内的抖动），这一轮也失败才按退避等。
    Failed,
    /// 服务端计划性关闭（排空、停机、再均衡）：窗口内随机时刻重连，优先 `prefer`；不计熔断。
    Planned { window_ms: Option<(u64, u64)> },
    /// 结束会话的踢线：终止，只能由用户动作离开。
    SessionEnded(ActionRequiredReason),
    /// 不结束会话的踢线（例如同设备替换、运维踢线）：按退避重连，不计熔断。
    Kicked,
}

pub fn classify_loss(reason: &DisconnectReason) -> LinkLoss {
    match reason {
        DisconnectReason::ClientRequested => LinkLoss::ClientRequested,
        DisconnectReason::ServerClose(close) => LinkLoss::Planned {
            window_ms: close
                .retry_window()
                .map(|(min, max)| (min.as_millis() as u64, max.as_millis() as u64)),
        },
        // 在线连接被终止类拒绝（升级门槛抬高）：与建连时被拒同样终止；其余拒绝类别不会以此上报。
        DisconnectReason::Rejected(rejection) => match classify_rejection(rejection) {
            RejectionKind::Terminal(reason) => LinkLoss::SessionEnded(reason),
            _ => LinkLoss::Failed,
        },
        DisconnectReason::Kicked {
            reason,
            ends_session: true,
        } => LinkLoss::SessionEnded(if reason.trim() == crate::error::APP_UNAVAILABLE {
            ActionRequiredReason::AppUnavailable
        } else {
            ActionRequiredReason::Kicked
        }),
        DisconnectReason::Kicked { .. } => LinkLoss::Kicked,
        DisconnectReason::HeartbeatTimeout => LinkLoss::Failed,
        DisconnectReason::PeerClosed { .. } | DisconnectReason::TransportError { .. } => {
            LinkLoss::Failed
        }
    }
}

/// 去相关抖动退避（decorrelated jitter）：`sleep = min(cap, random_between(base, prev × 3))`。
///
/// 比「指数 + 80–120% 抖动」在大规模重连时分布更均匀，也不会让大量客户端在同一个上限值处对齐。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Backoff {
    prev_ms: u64,
}

impl Backoff {
    pub fn reset(&mut self) {
        self.prev_ms = 0;
    }

    /// 下一次等待（毫秒）。`unit` 为 `[0, 1)` 的随机数。
    pub fn next(&mut self, base_ms: u64, cap_ms: u64, unit: f64) -> u64 {
        let base = base_ms.max(1);
        let cap = cap_ms.max(base);
        let prev = self.prev_ms.max(base);
        let high = prev.saturating_mul(3).max(base);
        let sleep = between(base, high, unit).min(cap);
        self.prev_ms = sleep;
        sleep
    }
}

/// `[low, high]` 中按 `unit ∈ [0,1)` 取值。
pub fn between(low: u64, high: u64, unit: f64) -> u64 {
    if high <= low {
        return low;
    }
    let unit = if unit.is_nan() {
        0.0
    } else {
        unit.clamp(0.0, 1.0)
    };
    low + ((high - low) as f64 * unit).round() as u64
}

#[derive(Debug, Clone, Copy)]
pub struct BackoffPolicy {
    pub base_ms: u32,
    pub cap_foreground_ms: u32,
    pub cap_background_ms: u32,
}

pub const CONNECTION_BACKOFF: BackoffPolicy = BackoffPolicy {
    base_ms: 1_000,
    cap_foreground_ms: 30_000,
    cap_background_ms: 300_000,
};

/// 退避的上下文。
#[derive(Debug, Clone, Copy)]
pub struct RetryContext {
    pub foreground: bool,
    /// 这一轮是服务端明确给出的故障（过载、暂时放不了行）：进 Recovering（对外 serviceUnavailable）。
    /// 传输层连不上不论连续失败多少轮都留在 Backoff（对外 reconnecting）。
    pub server_fault: bool,
    /// 服务端给出的重连窗口（计划性关闭、过载的 `retry_after`）。
    pub server_window_ms: Option<(u64, u64)>,
    pub now_ms: i64,
}

/// 下一轮的安排。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPlan {
    pub at_ms: i64,
    /// Backoff 或 Recovering。
    pub phase: LinkPhase,
}

/// 一轮连接失败后何时再试：去相关抖动，前台有人在等按前台上限，后台按后台上限。服务端给的窗口
/// 优先于这个上限（不早于服务端要求的时刻），但不超过后台上限。
pub fn plan_retry(
    backoff: &mut Backoff,
    policy: &BackoffPolicy,
    context: RetryContext,
    jitter_unit: f64,
    window_unit: f64,
) -> RetryPlan {
    let cap = if context.foreground {
        u64::from(policy.cap_foreground_ms)
    } else {
        u64::from(policy.cap_background_ms)
    };
    let mut sleep = backoff.next(u64::from(policy.base_ms), cap, jitter_unit);
    if let Some((min, max)) = context.server_window_ms {
        let window = between(min, max.max(min), window_unit);
        sleep = sleep.max(window.min(u64::from(policy.cap_background_ms)));
    }
    let at = context.now_ms.saturating_add(sleep as i64);
    RetryPlan {
        at_ms: at,
        phase: if context.server_fault {
            LinkPhase::Recovering
        } else {
            LinkPhase::Backoff
        },
    }
}

pub fn duration_ms(duration: Duration) -> u32 {
    duration.as_millis().min(u128::from(u32::MAX)) as u32
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/link/failover/tests.rs"]
mod tests;
