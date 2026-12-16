//! 平台闹钟唤醒（`lifecycle.wake`）：应用在后台时，平台（Android 的 while-idle 闹钟）按引擎给的时长
//! 叫醒设备一小会儿，引擎在这段时间里补上到期的心跳，答复链路在不在线、下次什么时候再叫醒。
//!
//! 心跳计时用单调时钟，息屏挂起时不走，闹钟就是补上这一拍的时机。距上次收发还不到「后台间隔减验活
//! 窗口」就不发包，只答复剩下的时长；到期了立即验活当前连接。链路不在时照推送唤醒连上
//! （[`WakeSource::Alarm`]）。答复照验活窗口的写法挂起，每处理完一个事件看一次：收到 PONG
//! （[`LinkSignal::Beat`]）、窗口过去没判死、新连接补完同步、预算用完，任一发生即答复。
//! 验活的 PONG 同样喂给心跳学习，闹钟验活本身就是学习样本。

use super::*;

/// 等闹钟答复的调用方与它们在等的事。
#[derive(Default)]
pub(super) struct AlarmWait {
    waiters: Vec<oneshot::Sender<WakeResult>>,
    /// 最晚这一刻答复（预算用完）。
    until: Option<i64>,
    /// 在等第几条连接对验活的应答，以及窗口过去的时刻。
    probe: Option<(u64, i64)>,
    /// 最近一次知道链路还活着的时刻（后台心跳得到应答、新连接补完同步），Unix 毫秒。
    heard_ms: i64,
}

impl AlarmWait {
    /// 定时器要等的最近一个时刻。
    pub(super) fn deadline(&self) -> Option<i64> {
        if self.waiters.is_empty() {
            return None;
        }
        [self.until, self.probe.map(|(_, at)| at)]
            .into_iter()
            .flatten()
            .min()
    }

    /// 链路此刻还活着：记下时刻，在等的验活有了结果。
    pub(super) fn heard(&mut self, now: i64) {
        self.heard_ms = now;
        self.probe = None;
    }
}

impl Supervisor {
    /// 平台叫醒了设备，最多给 `budget`。闹钟唤醒无事可做（前台、托管的平台、没有可用的会话）或预算
    /// 为零时立即答复；否则按链路的样子验活或连上，答复由 [`Self::settle_alarm`] 给出。
    pub(super) fn on_alarm(&mut self, budget: Duration, reply: oneshot::Sender<WakeResult>) {
        if budget.is_zero() || !self.alarm_wakes() {
            let _ = reply.send(self.wake_result());
            return;
        }
        let now = now_ms();
        let budget_ms = i64::from(duration_ms(budget.min(WAKE_BUDGET_CAP)));
        self.alarm.waiters.push(reply);
        // 同一时间只有一个预算：在等的那次不因新的闹钟延长。
        self.alarm.until.get_or_insert(now + budget_ms);
        match self.live.as_ref().map(|live| (live.epoch, live.syncing)) {
            Some((epoch, false)) => {
                let window = i64::from(duration_ms(probe_window(self.connection.rtt.get())));
                if self.alarm.probe.is_none() && self.beat_due(now, window) {
                    tracing::debug!("the background heartbeat is due; probing the link");
                    self.driver.probe();
                    self.alarm.probe = Some((epoch, now + window + PROBE_GRACE_MS));
                }
            }
            // 新连接正在补同步：等它补完。
            Some((_, true)) => {}
            // shortcut: 睡前已经排好的重试按单调时钟计，闹钟不把它提前，链路要等它到点才连；V2 若看到
            // 跨几次闹钟都连不回来，再让闹钟提前到期的重试。
            None => self.on_wake(budget, WakeSource::Alarm, None),
        }
    }

    /// 每处理完一个事件看一次：能答复了就答复所有在等的调用方。
    pub(super) fn settle_alarm(&mut self) {
        if self.alarm.waiters.is_empty() {
            return;
        }
        let now = now_ms();
        let probing = self.alarm.probe.and_then(|(epoch, at)| {
            self.live
                .as_ref()
                .filter(|live| live.epoch == epoch)
                .map(|_| at)
        });
        let settled = if !self.alarm_wakes() || (self.live.is_none() && !self.network_available) {
            true
        } else if self.link_ready() {
            match probing {
                // 窗口过去仍没判死：连接健康。
                Some(at) if at <= now => {
                    self.alarm.heard(now);
                    true
                }
                Some(_) => false,
                // 没在验活、验活已有应答，或验的那条连接已被补完同步的新连接取代。
                None => true,
            }
        } else {
            false
        };
        if !settled && self.alarm.until.is_none_or(|at| at > now) {
            return;
        }
        let result = self.wake_result();
        for waiter in self.alarm.waiters.drain(..) {
            let _ = waiter.send(result);
        }
        self.alarm.until = None;
        self.alarm.probe = None;
    }

    /// 后台里当前连接收到了 PONG：链路还活着。
    pub(super) fn on_alarm_beat(&mut self, epoch: u64) {
        if self.live.as_ref().is_some_and(|live| live.epoch == epoch) {
            self.alarm.heard(now_ms());
        }
    }

    /// 闹钟唤醒有事可做：应用在后台、平台后台保留链路、会话还能用。
    fn alarm_wakes(&self) -> bool {
        !self.foreground
            && self.profile.background == BackgroundMode::Standby
            && self.session.is_some()
            && self.phase != LinkPhase::Terminated
    }

    fn link_ready(&self) -> bool {
        self.live.as_ref().is_some_and(|live| !live.syncing)
            && matches!(self.phase, LinkPhase::Ready | LinkPhase::Degraded)
    }

    /// 此刻的答复。无事可做时不给下次唤醒的时长，平台据此停掉闹钟。
    fn wake_result(&self) -> WakeResult {
        WakeResult {
            online: self.link_ready(),
            next_wake_in_ms: self.alarm_wakes().then(|| self.next_beat_in_ms(now_ms())),
        }
    }

    /// 当前的后台间隔：这条连接学到的，没有连接时用接入策略的。
    fn background_interval_ms(&self) -> i64 {
        let interval = self.heartbeat.heartbeat().map_or(
            self.connection.link_policy().heartbeat.background_interval,
            |heartbeat| heartbeat.background_interval,
        );
        i64::try_from(interval.as_millis()).unwrap_or(i64::MAX)
    }

    /// 最近一次收发：发件箱的上行帧、后台心跳的应答、新连接补完同步。
    fn last_heard_ms(&self) -> i64 {
        self.driver.last_activity_ms().max(self.alarm.heard_ms)
    }

    /// 心跳到期了：距上次收发不短于后台间隔减去验活窗口（闹钟常被系统提前合批）。
    fn beat_due(&self, now: i64, window_ms: i64) -> bool {
        now.saturating_sub(self.last_heard_ms()) >= self.background_interval_ms() - window_ms
    }

    /// 下一拍还要多久：上次收发 + 后台间隔 − 现在。链路不在时等一个完整的后台间隔再来。
    fn next_beat_in_ms(&self, now: i64) -> u64 {
        let interval = self.background_interval_ms();
        let remaining = if self.live.is_some() {
            self.last_heard_ms()
                .saturating_add(interval)
                .saturating_sub(now)
        } else {
            interval
        };
        u64::try_from(remaining.clamp(0, interval)).unwrap_or(0)
    }
}
