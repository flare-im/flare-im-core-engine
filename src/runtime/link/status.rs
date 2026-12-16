//! 连接状态：链路状态机的内部阶段，与对外唯一的连接事件 `connection://status`。
//!
//! 内部阶段比对外阶段细（Resolving / Connecting / Authenticating 对用户都是「正在连接」），
//! 对外只给 Kit 需要区分的九种；显示与否、文案、延迟阈值全部由 Kit 按 `phase` 决定，宿主不再判断。

pub use crate::domain::link::event::{
    ActionRequiredReason, ConnectionPhase, ConnectionStatus, LinkQuality, RetryReason, SwitchReason,
};

/// 链路状态机的内部阶段（§3.11）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkPhase {
    /// 没有会话，或会话已主动断开。
    Idle,
    /// 正在准备地址与连接令牌。
    Resolving,
    /// 正在建传输（交错竞速）。
    Connecting,
    /// 传输已建、等待 CONNECT_ACK。交错竞速把这一段合并在一次握手里，这里只在续期后的重连中短暂出现。
    Authenticating,
    /// 已收到 CONNECT_ACK，补同步进行中。发件箱已恢复。
    Syncing,
    Ready,
    /// 连接还在，但有理由怀疑它（网络变化、心跳 RTT 劣化）：已发起验活，等结果。
    Degraded,
    /// 本轮连接失败（传输层连不上），按退避等待下一轮。
    Backoff,
    /// 服务端明确给出故障（过载、暂时放不了行）：不早于它给的时刻、按退避重连。
    Recovering,
    /// 设备没有网络：停止一切尝试，发件箱计时冻结。
    Suspended,
    /// 已托管：应用在后台，提示交给了推送通道，链路由引擎自己关掉。没有连接，不重连，也不设任何
    /// 重试定时；只由回到前台或显式的重连请求离开，网络变化不动它。
    Parked,
    /// 只能由用户动作离开（重新登录、升级后重启）。
    Terminated,
}

/// 链路此刻的事实，由状态机维护；[`project`] 把它投影成对外状态。
#[derive(Debug, Clone, Default)]
pub struct LinkFacts {
    /// 本会话里是否已经上线过：首次建连显示「正在连接」，之后的建连显示「正在切换线路」。
    pub was_online: bool,
    pub protocol: Option<String>,
    pub rtt_ms: Option<u32>,
    pub attempt: u32,
    pub next_retry_at: Option<i64>,
    pub retry_reason: Option<RetryReason>,
    pub switch_reason: Option<SwitchReason>,
    pub action_reason: Option<ActionRequiredReason>,
    pub development_mode: bool,
}

/// 内部阶段 + 事实 → 对外状态（§3.11 表）。纯函数，便于逐行单测。
pub fn project(phase: LinkPhase, facts: &LinkFacts) -> ConnectionStatus {
    let mut status = ConnectionStatus::idle(facts.development_mode);
    let located = |status: &mut ConnectionStatus| {
        status.protocol = facts.protocol.clone();
    };
    match phase {
        LinkPhase::Idle => {}
        LinkPhase::Resolving | LinkPhase::Connecting | LinkPhase::Authenticating => {
            located(&mut status);
            status.attempt = facts.attempt;
            if facts.was_online {
                status.phase = ConnectionPhase::Switching;
                status.reason = facts.switch_reason.map(|reason| reason.as_str().to_owned());
            } else {
                status.phase = ConnectionPhase::Connecting;
            }
        }
        LinkPhase::Syncing => {
            located(&mut status);
            status.phase = ConnectionPhase::Syncing;
            status.rtt_ms = facts.rtt_ms;
        }
        // 托管对外仍是 online，与 Ready 的投影逐字段相同，所以在线时进后台不会多发一个状态事件。
        // 托管是引擎自己做的交接，不是故障。进后台那一刻的界面会被系统留作快照，回来时用户第一眼
        // 看到的就是它：这里若报成 reconnecting 或 waitingForNetwork，快照里就留着一条错误横幅。
        // 回到前台立即建连，状态照常走 switching → syncing → online，快的时候不到 Kit 的显示阈值，
        // 界面上什么都不出现；连不上再按真实结果显示横幅。
        LinkPhase::Ready | LinkPhase::Degraded | LinkPhase::Parked => {
            located(&mut status);
            status.phase = ConnectionPhase::Online;
            status.rtt_ms = facts.rtt_ms;
            status.quality = Some(if phase == LinkPhase::Degraded {
                LinkQuality::Poor
            } else {
                LinkQuality::Good
            });
        }
        LinkPhase::Backoff => {
            located(&mut status);
            status.phase = ConnectionPhase::Reconnecting;
            status.attempt = facts.attempt;
            status.next_retry_at = facts.next_retry_at;
            status.reason = facts.retry_reason.map(|reason| reason.as_str().to_owned());
        }
        LinkPhase::Recovering => {
            status.phase = ConnectionPhase::ServiceUnavailable;
            status.attempt = facts.attempt;
            status.next_retry_at = facts.next_retry_at;
            status.reason = facts.retry_reason.map(|reason| reason.as_str().to_owned());
        }
        LinkPhase::Suspended => {
            status.phase = ConnectionPhase::WaitingForNetwork;
        }
        LinkPhase::Terminated => {
            status.phase = ConnectionPhase::ActionRequired;
            status.reason = Some(
                facts
                    .action_reason
                    .unwrap_or(ActionRequiredReason::Expired)
                    .as_str()
                    .to_owned(),
            );
        }
    }
    status
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/link/status/tests.rs"]
mod tests;
