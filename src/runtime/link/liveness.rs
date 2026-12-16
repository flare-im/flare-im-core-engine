//! 验活与握手的时限随测得的往返时间放宽（§4.3 自适应验活）。
//!
//! 固定的 5 秒验活窗口与 8 秒握手时限在 RTT 抖到 5 秒以上的弱网里会把健康但慢的连接判死，
//! 判死之后每轮握手又差一点超时，一次误杀就成了持续断开。这里维护一份平滑 RTT，验活窗口、
//! 发送卡住起验的时刻与握手时限都从它算出；样本来自握手耗时与心跳往返。

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// 验活窗口的下限与上限：快网上几秒内戳穿半开连接，慢网上也不至于等太久才发现。
pub(crate) const PROBE_WINDOW_FLOOR: Duration = Duration::from_secs(5);
pub(crate) const PROBE_WINDOW_CAP: Duration = Duration::from_secs(15);
/// 帧交给传输层后最早多久没回执就起验；慢网上按 2 × RTT 推迟，上限同验活窗口。
pub(crate) const SEND_STALL_FLOOR: Duration = Duration::from_millis(1_500);
/// 握手时限：快网上的下限，以及最长等多久。
pub(crate) const CONNECT_TIMEOUT_FLOOR: Duration = Duration::from_secs(8);
pub(crate) const CONNECT_TIMEOUT_CAP: Duration = Duration::from_secs(30);

/// 平滑往返时间（毫秒，0 表示还没有样本）。涨得快、落得慢：样本比当前值大就直接取样本，
/// 小就按 1/8 收敛。宁可多等一会儿，也不把一条刚变慢的健康连接判死。
#[derive(Debug, Default)]
pub(crate) struct LinkRtt(AtomicU32);

impl LinkRtt {
    pub(crate) fn observe(&self, sample: Duration) {
        let sample = u32::try_from(sample.as_millis()).unwrap_or(u32::MAX).max(1);
        // 只有链路状态机写（单个 actor），先读后写不会与另一次写交错。
        let current = self.0.load(Ordering::Relaxed);
        let next = if current == 0 || sample >= current {
            sample
        } else {
            current - (current - sample) / 8
        };
        self.0.store(next, Ordering::Relaxed);
    }

    pub(crate) fn get(&self) -> Option<Duration> {
        match self.0.load(Ordering::Relaxed) {
            0 => None,
            ms => Some(Duration::from_millis(u64::from(ms))),
        }
    }
}

/// 一次即时验活等 PONG 的窗口：clamp(3 × RTT, 5 s, 15 s)，取整到秒（换窗口要重配连接，别每个样本都换）。
pub(crate) fn probe_window(rtt: Option<Duration>) -> Duration {
    let window = rtt.map_or(PROBE_WINDOW_FLOOR, |rtt| rtt * 3);
    Duration::from_secs(window.as_secs_f64().ceil() as u64)
        .clamp(PROBE_WINDOW_FLOOR, PROBE_WINDOW_CAP)
}

/// 发出去多久还没回执就起验：clamp(2 × RTT, 1.5 s, 15 s)。
pub(crate) fn send_stall_after(rtt: Option<Duration>) -> Duration {
    rtt.map_or(SEND_STALL_FLOOR, |rtt| rtt * 2)
        .clamp(SEND_STALL_FLOOR, PROBE_WINDOW_CAP)
}

/// 一次握手（传输、TLS、升级、CONNECT 各要一个往返）的时限：8 s + 4 × RTT；本次恢复里每失败
/// 一轮再翻一倍，免得一次误杀之后 RTT 估计跟不上、每轮都差一点超时。上限 30 s。
pub(crate) fn connect_timeout(rtt: Option<Duration>, failed_rounds: u32) -> Duration {
    let by_rtt = CONNECT_TIMEOUT_FLOOR + rtt.unwrap_or_default() * 4;
    let by_failures = CONNECT_TIMEOUT_FLOOR * (1u32 << failed_rounds.min(3));
    by_rtt.max(by_failures).min(CONNECT_TIMEOUT_CAP)
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/link/liveness/tests.rs"]
mod tests;
