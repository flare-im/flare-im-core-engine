use super::*;

impl Supervisor {
    pub(super) async fn on_signal(&mut self, signal: LinkSignal) {
        match signal {
            LinkSignal::Lost { epoch, reason } => self.on_lost(epoch, reason).await,
            LinkSignal::RoundTrip { epoch, rtt } => self.on_round_trip(epoch, rtt),
            LinkSignal::Beat { epoch } => {
                self.on_alarm_beat(epoch);
                self.on_background_beat(epoch);
            }
        }
    }

    /// 后台心跳学习只在保留链路的手机上做：iOS 进后台就托管，桌面与 Web 没有蜂窝模块要省。
    pub(super) fn learns_heartbeat(&self) -> bool {
        self.profile.mobile && self.profile.background == BackgroundMode::Standby
    }

    /// 后台里当前连接的一次心跳得到了应答：连续够了就拉长后台间隔，把新的节奏交给这条连接。
    pub(super) fn on_background_beat(&mut self, epoch: u64) {
        if !self.learns_heartbeat()
            || self.foreground
            || self.live.as_ref().is_none_or(|live| live.epoch != epoch)
        {
            return;
        }
        let outcome = self
            .heartbeat
            .on_beat(&self.connection.heartbeat_learning, epoch, now_ms());
        if let Some(BeatOutcome::Retune(heartbeat)) = outcome {
            tracing::debug!(
                background_interval_sec = heartbeat.background_interval.as_secs(),
                "the background heartbeat held; lengthening it on this network"
            );
            self.retune_heartbeat(heartbeat);
            // 服务端按声明的间隔定空闲期限：后台间隔换了就重报，免得新间隔超过旧期限被回收。
            self.report_background_change();
        }
    }

    /// 把新的心跳节奏交给当前连接。要等连接的锁（发送等回执时一直占着），放到后台。
    pub(super) fn retune_heartbeat(&self, heartbeat: LinkHeartbeat) {
        let driver = self.driver.clone();
        let probe_timeout = self.heartbeat.probe_timeout();
        spawn_background(async move {
            driver.retune_heartbeat(heartbeat, probe_timeout).await;
        });
    }

    /// 测得一次往返：记进平滑 RTT，验活窗口变了就交给当前连接。
    pub(super) fn observe_rtt(&mut self, sample: Duration) {
        self.connection.rtt.observe(sample);
        if let Some(heartbeat) = self
            .heartbeat
            .set_probe_timeout(probe_window(self.connection.rtt.get()))
        {
            self.retune_heartbeat(heartbeat);
        }
    }

    pub(super) async fn on_lost(&mut self, epoch: u64, reason: DisconnectReason) {
        // 旧连接的迟到断开（切换后被网关替换、被我们关掉）一律丢弃。
        if !self.epoch.is_current(epoch)
            || self.live.as_ref().is_none_or(|live| live.epoch != epoch)
        {
            return;
        }
        self.live = None;
        tracing::info!(%reason, "link lost");
        // 后台空闲时在当前间隔上死了：这张网的 NAT 撑不了这么久，记下上限，下一条连接退回去。
        if self.learns_heartbeat()
            && !self.foreground
            && self.network_available
            && matches!(classify_loss(&reason), LinkLoss::Failed)
        {
            let now = now_ms();
            let idle_ms = now.saturating_sub(self.driver.last_activity_ms());
            if let Some(ceiling) = self.heartbeat.on_idle_death(
                &self.connection.heartbeat_learning,
                epoch,
                idle_ms,
                now,
            ) {
                tracing::info!(
                    background_interval_sec = ceiling,
                    "the link died idle in the background; capping the heartbeat on this network"
                );
            }
        }
        self.heartbeat.clear();

        self.op = None;
        self.hand_over = None;
        self.degraded_until = None;
        self.next_maintenance = None;
        self.outbox_held = false;
        self.offline_grace_until = None;
        let loss = classify_loss(&reason);
        self.link_lost_at = Some(now_ms());
        self.driver.link_down().await;
        match loss {
            LinkLoss::SessionEnded(reason) => self.terminate(reason).await,
            _ if self.parks_in_background() => self.settle_parked(),
            _ if !self.network_available => self.set_phase(LinkPhase::Suspended),
            LinkLoss::Planned { window_ms, .. } => {
                let delay_ms = window_ms.map_or(0, |(min, max)| between(min, max, unit()));
                let at = now_ms() + delay_ms as i64;
                self.facts.switch_reason = Some(SwitchReason::Drain);
                self.facts.next_retry_at = Some(at);
                self.retry_at = Some(at);
                self.set_phase(LinkPhase::Resolving);
            }
            LinkLoss::Failed
                if self.last_immediate_round_at.is_none_or(|at| {
                    now_ms().saturating_sub(at) >= IMMEDIATE_ROUND_MIN_INTERVAL_MS
                }) =>
            {
                // 网络多半还好（NAT 回收、对端关闭）：不先退避，立即开一轮，对外报 switching；
                // 这一轮也失败才按退避等。抖动免得同时断开的一批客户端撞在同一刻。
                let now = now_ms();
                self.last_immediate_round_at = Some(now);
                self.facts.retry_reason = None;
                self.facts.switch_reason = Some(SwitchReason::Failure);
                self.facts.attempt = 1;
                self.retry_at = Some(now + between(0, FIRST_ROUND_JITTER_MS, unit()) as i64);
                self.set_phase(LinkPhase::Resolving);
            }
            // 刚立即重连过又断了（闪断），或不结束会话的踢线：按退避等。
            LinkLoss::Failed | LinkLoss::Kicked => {
                self.facts.retry_reason = None;
                self.schedule_retry(None);
            }
            LinkLoss::ClientRequested => {}
        }
    }

    pub(super) fn on_round_trip(&mut self, epoch: u64, rtt: Duration) {
        let Some(live) = self.live.as_ref() else {
            return;
        };
        if live.epoch != epoch || self.last_rtt == Some(rtt) {
            return;
        }
        self.last_rtt = Some(rtt);
        self.observe_rtt(rtt);
        let rtt_ms = duration_ms(rtt);
        self.facts.rtt_ms = Some(rtt_ms);
        match self.phase {
            LinkPhase::Ready if rtt_ms >= POOR_RTT_MS => {
                self.degraded_by_rtt = true;
                self.set_phase(LinkPhase::Degraded);
            }
            LinkPhase::Degraded
                if self.degraded_by_rtt
                    && rtt_ms < POOR_RTT_MS
                    && self.degraded_until.is_none() =>
            {
                self.degraded_by_rtt = false;
                self.set_phase(LinkPhase::Ready);
            }
            _ => self.publish(),
        }
    }

    // ---------------------------------------------------------------- 定时
}
