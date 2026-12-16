//! 设备网络的变化：「没网」先给还在的连接一段宽限，网络回来时立即放开发件箱、同时验活。
//!
//! 切 Wi-Fi / 蜂窝时系统常先报一瞬「没网」，连接其实还活着。平台包只转告原始事实，宽限只在这里
//! 做一处，各平台包不必各写防抖。

use super::*;

/// 设备报告没网而连接还在：这么久之内网络回来，对外阶段不变、发件箱不停。
pub(super) const NETWORK_LOSS_GRACE_MS: i64 = 2_000;

impl Supervisor {
    pub(super) async fn on_network(&mut self, available: bool, changed: bool) {
        self.network_available = available;
        if self.session.is_none() || self.phase == LinkPhase::Terminated {
            return;
        }
        if self.phase == LinkPhase::Parked {
            // 已托管：网络变化不动链路，只记下可用性，回到前台时按它决定是连还是等网络。
            return;
        }
        if !available {
            if self.live.is_some() && self.phase != LinkPhase::Suspended {
                // 连接还在：先不改对外阶段、不停发件箱，宽限到了仍没网再挂起。
                self.offline_grace_until
                    .get_or_insert(now_ms() + NETWORK_LOSS_GRACE_MS);
                return;
            }
            self.suspend().await;
            return;
        }
        self.offline_grace_until = None;
        if changed
            && self.live.is_some()
            && self.learns_heartbeat()
            && let Some(heartbeat) = self.heartbeat.on_network(
                &self.connection.heartbeat_learning,
                self.connection.net(),
                now_ms(),
            )
        {
            // 连接还在、换了网：后台间隔换成新网络学到的值。
            self.retune_heartbeat(heartbeat);
            self.report_background_change();
        }
        if let Some(syncing) = self.live.as_ref().map(|live| live.syncing) {
            // 连接还在：先验活（旧路径上的连接常被中间设备静默丢弃），窗口内判死就走断线路径。
            self.driver.probe();
            let window = i64::from(duration_ms(probe_window(self.connection.rtt.get())));
            self.degraded_until = Some(now_ms() + window + PROBE_GRACE_MS);
            self.degraded_by_rtt = false;
            if std::mem::take(&mut self.outbox_held) {
                // 停着的发件箱不等验活结果就放开：重发靠 client_msg_id 幂等，连接若死了，断线路径会
                // 再暂停它、换新连接后重发。补一次不抢占的同步，不等它收尾。
                drop(self.driver.link_up(LinkUp::Resumed).await);
            }
            self.set_phase(if syncing {
                LinkPhase::Syncing
            } else {
                LinkPhase::Degraded
            });
            return;
        }
        if matches!(
            self.phase,
            LinkPhase::Suspended | LinkPhase::Backoff | LinkPhase::Recovering
        ) {
            self.backoff.reset();
            self.failed_rounds = 0;
            self.background_rounds = 0;
            self.begin_round();
        }
    }

    /// 宽限到了：网络还没回来、连接还在，照没网处理。
    pub(super) async fn on_offline_grace_elapsed(&mut self) {
        if !self.network_available
            && self.live.is_some()
            && !matches!(
                self.phase,
                LinkPhase::Idle | LinkPhase::Parked | LinkPhase::Terminated
            )
        {
            self.suspend().await;
        }
    }

    /// 没网：停止一切尝试；连接若还在就留着（网络可能只是抖了一下），发件箱停着等网络回来。
    async fn suspend(&mut self) {
        self.offline_grace_until = None;
        self.round = None;
        self.retry_at = None;
        if self.live.is_none() {
            self.op = None;
        }
        self.outbox_held = self.live.is_some();
        self.driver.link_down().await;
        self.set_phase(LinkPhase::Suspended);
    }
}
