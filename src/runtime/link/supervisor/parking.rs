use super::*;

impl Supervisor {
    pub(super) async fn on_app_state(&mut self, foreground: bool) {
        let was_foreground = self.foreground;
        self.foreground = foreground;
        if was_foreground != foreground {
            // 只数后台里连续得到应答的心跳：前后台一换就从头数。
            self.heartbeat.restart(now_ms());
        }

        if !foreground {
            if was_foreground {
                self.on_backgrounded().await;
            }

            return;
        }
        if was_foreground || self.session.is_none() {
            return;
        }
        self.background_rounds = 0;
        // 唤醒途中回到前台：唤醒到此为止，之后一切照前台的做法（正在连的接着连，连上的留着）。
        self.wake_until = None;
        if self.hand_over.take().is_some() {
            // 交接到一半用户回来了：放弃托管，连接留着。下面的 ACTIVE 上报同时让服务端收回提示。
            tracing::info!("back in the foreground during the hand-over; keeping the link");
        }
        if self.live.is_some() {
            self.report_device_state();
        }

        match self.phase {
            // 托管后回来：立即连，不用退避；补同步随新连接照常进行。
            LinkPhase::Parked => {
                self.backoff.reset();
                self.failed_rounds = 0;
                if self.network_available {
                    self.begin_round();
                } else {
                    // 停靠期间断网了：等网络回来（发件箱在托管时已暂停）。
                    self.set_phase(LinkPhase::Suspended);
                }
            }
            // 回到前台：后台的长退避不该让用户等，立即一轮。
            LinkPhase::Backoff | LinkPhase::Recovering if self.network_available => {
                self.backoff.reset();
                self.begin_round();
            }
            _ => {}
        }
    }

    /// 此刻该报给服务端的设备状态（不含托管）：前台 `ACTIVE`；后台看本进程能不能自己提示。
    pub(super) fn device_state(&self) -> DeviceLinkState {
        if self.foreground {
            DeviceLinkState::Active
        } else {
            self.reach.background_state()
        }
    }

    /// 此刻这条连接用的心跳间隔：前台是前台间隔，后台是当前的后台间隔（学到的值）。服务端按它放宽
    /// 这条连接的空闲期限；没有连接时为 `None`。
    pub(super) fn heartbeat_interval(&self) -> Option<Duration> {
        self.heartbeat.heartbeat().map(|heartbeat| {
            if self.foreground {
                heartbeat.interval
            } else {
                heartbeat.background_interval
            }
        })
    }

    /// 把此刻的设备状态连同心跳间隔报给服务端。
    pub(super) fn report_device_state(&self) {
        self.driver
            .report_device_state(self.device_state(), self.heartbeat_interval());
    }

    /// 后台里要报的变了（后台展示方接上或卸下、后台间隔换了）：链路在就重报。前台总是 ACTIVE；交接中
    /// 的连接马上要关，再报别的状态会把托管作废。
    pub(super) fn report_background_change(&self) {
        if self.live.is_some() && !self.foreground && self.hand_over.is_none() {
            self.report_device_state();
        }
    }

    /// 后台展示方接上或卸下：前台始终是 ACTIVE，交接中的连接马上要关，都不重报。
    /// 托管平台在后台卸下展示方（短后台宽限即将到期）时立即优雅交接进入 Park；其余情况重报设备状态。
    pub(super) async fn on_device_state_changed(&mut self) {
        if self.foreground
            || self.session.is_none()
            || self.phase == LinkPhase::Terminated
            || self.hand_over.is_some()
        {
            return;
        }
        if self.reach.parks_now() {
            if self.phase != LinkPhase::Parked {
                self.hand_over_or_park().await;
            }
        } else if self.live.is_some() {
            self.report_device_state();
        }
    }

    /// 应用进了后台。未进入即时托管时（保留链路的平台，或托管平台在宿主持有短后台宽限且接上后台
    /// 展示方期间）保持链路并报 `STANDBY` / `DEFERRED`；否则把提示交给推送通道后关掉链路。
    pub(super) async fn on_backgrounded(&mut self) {
        if self.session.is_none() || self.phase == LinkPhase::Terminated {
            return;
        }
        if self.reach.parks_now() {
            self.hand_over_or_park().await;
        } else if self.live.is_some() {
            // shortcut: 已经开着的 QUIC 链路转后台不为改用 WebSocket 重连，后台照策略间隔跳、不学；
            // K2 实测后台 QUIC 的存活后再定要不要换。
            self.report_device_state();
        }
    }

    /// 托管的平台把提示交回推送通道：有连接先交接再关（交接与命令并发等待，用户马上回来时丢弃它
    /// 即可）；没有连接可交接（正在建连、退避、等网络）就直接停靠，回到前台再连。
    pub(super) async fn hand_over_or_park(&mut self) {
        match self.live.as_ref().map(|live| live.epoch) {
            Some(epoch) => {
                let driver = self.driver.clone();
                let heartbeat_interval = self.heartbeat_interval();
                self.hand_over = Some(boxed(async move {
                    let acked = driver.hand_over(heartbeat_interval).await;
                    HandOver { epoch, acked }
                }));
            }
            None => self.park().await,
        }
    }

    /// 唤醒（应用在后台）。链路停着（托管、空闲，或后台用完重连预算停在退避里）就立即按此刻的
    /// 后台状态建连，连上后照常补同步；`budget` 到了由 [`Self::end_wake`] 收尾。
    ///
    /// 同一时间只有一次唤醒：在跑的那次不因新的唤醒延长，新来的等它的结果。前台、链路已在或正在连
    /// 时不另起唤醒（前台与在线的链路本来就在收消息），等的一方等链路补完同步；没有会话、没有网络、
    /// 已终止时连不上，等的一方立即得到 `false`。
    pub(super) fn on_wake(
        &mut self,
        budget: Duration,
        source: WakeSource,
        done: Option<oneshot::Sender<bool>>,
    ) {
        if let Some(done) = done {
            self.wake_waiters.push(done);
        }
        if self.session.is_none()
            || self.phase == LinkPhase::Terminated
            || (!self.network_available && self.offline_grace_until.is_none())
            || budget.is_zero()
        {
            self.answer_wake(false);
            return;
        }
        if self.live.as_ref().is_some_and(|live| !live.syncing)
            && matches!(self.phase, LinkPhase::Ready | LinkPhase::Degraded)
        {
            self.answer_wake(true);
            return;
        }
        if self.foreground || self.wake_until.is_some() {
            return;
        }
        // 后台用完重连预算停下的：停在退避阶段，但没有下一次重试的时刻。
        let stopped = match self.phase {
            LinkPhase::Parked | LinkPhase::Idle => true,
            LinkPhase::Backoff | LinkPhase::Recovering => self.retry_at.is_none(),
            _ => false,
        };
        if !stopped {
            return;
        }
        let budget_ms = duration_ms(budget.min(WAKE_BUDGET_CAP));
        tracing::info!(
            budget_ms,
            source = source.as_str(),
            "woken in the background; connecting"
        );
        self.wake_until = Some(now_ms() + i64::from(budget_ms));
        self.backoff.reset();
        self.failed_rounds = 0;
        // 不清后台重连轮数：唤醒的这一轮照样计入，连不上时链路仍按后台预算停下。
        self.begin_round();
    }

    /// 答复等唤醒结果的调用方。
    pub(super) fn answer_wake(&mut self, ready: bool) {
        for waiter in self.wake_waiters.drain(..) {
            let _ = waiter.send(ready);
        }
    }

    /// 唤醒的预算用完，应用还在后台：托管的平台像进后台时那样把提示交回推送通道（有连接先交接再关，
    /// 没有就直接停靠）；保留链路的平台什么都不动，链路留着，照旧受后台重连预算约束。
    pub(super) async fn end_wake(&mut self) {
        if self.foreground
            || self.session.is_none()
            || self.profile.background != BackgroundMode::Park
            || matches!(self.phase, LinkPhase::Parked | LinkPhase::Terminated)
            || self.hand_over.is_some()
        {
            return;
        }
        tracing::info!("the push wake's budget is spent; parking again");
        self.hand_over_or_park().await;
    }

    pub(super) async fn on_handed_over(&mut self, handed_over: HandOver) {
        // 回到前台时交接已被丢弃；连接在交接期间断了或换了的，各自的路径已经处理。
        let current = self
            .live
            .as_ref()
            .is_some_and(|live| live.epoch == handed_over.epoch);
        if self.foreground || !current {
            return;
        }
        if !handed_over.acked {
            // 没等到应答也照样关：连接关闭时服务端把没确认的帧交给推送，提示不会漏。
            tracing::warn!("no answer to the parking report in time; parking anyway");
        }
        self.park().await;
    }

    /// 应用在后台，而这个平台此刻应当停靠（未持有短后台保活窗口）：此时引擎不自己建连。
    pub(super) fn parks_in_background(&self) -> bool {
        !self.foreground && self.reach.parks_now()
    }

    /// 停靠：关掉连接（有的话，按托管关闭），之后不重连、不设重试定时。
    pub(super) async fn park(&mut self) {
        // 先丢掉进行中的建连，再关：免得刚建好的连接留在槽里没人管。
        self.op = None;
        self.round = None;
        if self.live.take().is_some() {
            self.link_lost_at = Some(now_ms());
            self.driver.close_parked().await;
        } else {
            self.driver.close().await;
        }
        self.driver.link_down().await;
        self.settle_parked();
    }

    /// 进入 [`LinkPhase::Parked`]。调用时连接已经不在、发件箱已暂停。
    pub(super) fn settle_parked(&mut self) {
        tracing::info!("link parked; alerts are left to the push channel");
        // 作废这条连接：迟到的帧与断开都不再算数。
        self.epoch.advance();
        self.op = None;
        self.hand_over = None;
        // 停靠了，进行中的唤醒（若有）也到此为止。
        self.wake_until = None;
        self.answer_wake(false);
        self.heartbeat.clear();
        self.round = None;
        self.live = None;
        self.retry_at = None;
        self.degraded_until = None;
        self.next_maintenance = None;
        self.outbox_held = false;
        self.offline_grace_until = None;
        self.facts.next_retry_at = None;
        self.facts.attempt = 0;
        self.facts.switch_reason = None;

        // 首次建连途中进了后台：会话保留，登录照常成功，回到前台再连。
        self.answer_start(Ok(()));
        self.set_phase(LinkPhase::Parked);
    }

    /// 没有人在等的时候（应用在后台）还能不能自己再发起一轮：手机用完后台预算就不能了，不论它在
    /// 后台报的是 `STANDBY` 还是 `DEFERRED`（进程随时会被冻结，这与有没有后台展示方无关）。
    pub(super) fn may_retry_unattended(&self) -> bool {
        unattended_round_allowed(self.foreground, self.profile.mobile, self.background_rounds)
    }

    /// 应用在后台时还能不能自己安排下一轮。不能时已经停好（托管的平台停靠；保留链路的手机用完预算
    /// 后原地停下），调用方直接返回。
    pub(super) fn stops_unattended_retry(&mut self) -> bool {
        if self.parks_in_background() {
            self.settle_parked();
            return true;
        }
        if self.may_retry_unattended() {
            return false;
        }
        tracing::info!(
            rounds = self.background_rounds,
            "background reconnect budget spent; waiting for the foreground, the network or a retry"
        );
        self.retry_at = None;
        self.facts.attempt = self.failed_rounds;
        self.facts.next_retry_at = None;

        // 停在和退避时相同的阶段，只是没有下一次重试的时刻。
        let recovering = self
            .facts
            .retry_reason
            .is_some_and(RetryReason::is_server_fault);
        self.set_phase(if recovering {
            LinkPhase::Recovering
        } else {
            LinkPhase::Backoff
        });
        true
    }

    // ---------------------------------------------------------------- 连接信号
}
