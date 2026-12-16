use super::*;

impl LinkHandle {
    /// 启动状态机。`bus` 是会话的事件总线（`connection://status` 等从这里发出）。
    ///
    /// `network_available` 是宿主此前报过的网络可用性（没报过为 `true`）：平台常在登录前首报、之后对
    /// 相同状态去重，新建的状态机必须从它起步，否则离线时登录看不到「等网络」。
    ///
    /// `reach` 是引擎的设备可达状态：平台进后台后链路保留还是托管、后台重连受不受预算约束，以及
    /// 后台里本进程能不能自己提示（决定报 `STANDBY` 还是 `DEFERRED`）。
    ///
    /// `outbox_waiting` 由发件箱在链路断开期间有消息入队时通知。
    pub fn spawn(
        driver: Arc<dyn LinkDriver>,
        connection: Arc<ConnectionRuntime>,
        bus: EventBus,
        network_available: bool,
        reach: Arc<DeviceReach>,
        outbox_waiting: Arc<Notify>,
    ) -> Self {
        let (commands_tx, commands_rx) = mpsc::channel(COMMAND_CAPACITY);
        let (signals_tx, signals_rx) = mpsc::channel(SIGNAL_CAPACITY);
        let epoch = ConnectionEpoch::new();
        let development_mode = connection.development_mode();
        let mut initial = ConnectionStatus::idle(development_mode);
        initial.endpoint_revision = connection.endpoint_revision();
        let status = Arc::new(ArcSwap::from_pointee(initial));
        let signals = LinkSignals {
            tx: signals_tx.clone(),
            epoch: epoch.clone(),
        };
        let parks = reach.profile().background == BackgroundMode::Park;
        let supervisor = Supervisor {
            driver,
            connection: connection.clone(),
            bus,
            status: status.clone(),
            epoch,
            commands: commands_rx,
            signals: signals_rx,
            signal_tx: signals_tx,
            phase: LinkPhase::Idle,
            facts: LinkFacts {
                development_mode,
                ..LinkFacts::default()
            },
            session: None,
            stopped_user: None,
            live: None,
            round: None,
            op: None,
            hand_over: None,
            timer: None,
            retry_at: None,
            degraded_until: None,
            degraded_by_rtt: false,
            outbox_held: false,
            offline_grace_until: None,
            next_maintenance: None,
            backoff: Backoff::default(),
            failed_rounds: 0,
            last_immediate_round_at: None,
            foreground: true,
            profile: reach.profile(),
            reach,
            background_rounds: 0,
            wake_until: None,
            wake_waiters: Vec::new(),
            heartbeat: HeartbeatTrial::default(),
            alarm: AlarmWait::default(),
            parking_waiters: Vec::new(),
            network_available,
            link_lost_at: None,
            last_rtt: None,
            published: None,
            outbox_waiting,
        };
        let worker = spawn_background_task(supervisor.run());
        Self {
            commands: commands_tx,
            signals,
            status,
            connection,
            parks,
            _worker: Arc::new(WorkerGuard(worker)),
        }
    }

    pub fn connection(&self) -> &Arc<ConnectionRuntime> {
        &self.connection
    }

    /// 监听器用的信号出口。
    pub fn signals(&self) -> LinkSignals {
        self.signals.clone()
    }

    async fn command(&self, command: LinkCommand) {
        if self.commands.send(command).await.is_err() {
            tracing::warn!("link supervisor is gone; command dropped");
        }
    }

    /// 开始（或继续）会话的链路。答复在两种时候到来：
    /// - `Ok`：已上线（收到 CONNECT_ACK），或首轮没连上但链路保留会话、自己按退避重试（没网、所有接入点
    ///   都连不上、服务端限流、接入清单或令牌暂时拿不到——即 [`crate::error::link_keeps_session`]
    ///   那些）。在不在线只由 `connection://status` 表达。
    /// - `Err`：链路无法继续（鉴权失败且续期没换到、需要升级、配置错误、被踢、会话被停）。
    pub async fn start(&self, user_id: &str, tokens: Arc<dyn LinkTokenSource>) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.command(LinkCommand::Start {
            user_id: user_id.to_owned(),
            tokens,
            reply,
        })
        .await;
        rx.await.unwrap_or_else(|_| {
            Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "link stopped before the connection was established",
            ))
        })
    }

    /// Stop link work and report whether a started link was stopped.
    pub async fn stop(&self) -> bool {
        let (reply, rx) = oneshot::channel();
        self.command(LinkCommand::Stop { reply }).await;
        rx.await.unwrap_or(false)
    }

    pub async fn reconnect_now(&self) {
        self.command(LinkCommand::ReconnectNow).await;
    }

    pub async fn protocol_mode_changed(&self) {
        self.command(LinkCommand::ProtocolModeChanged).await;
    }

    pub async fn replace_endpoints(&self, endpoints: CoreEndpoints) -> Result<EndpointUpdate> {
        let (reply, response) = oneshot::channel();
        self.command(LinkCommand::ReplaceEndpoints { endpoints, reply })
            .await;
        response.await.unwrap_or_else(|_| {
            Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "link stopped while replacing endpoints",
            ))
        })
    }

    pub async fn network_changed(&self, available: bool, changed: bool) {
        self.command(LinkCommand::Network { available, changed })
            .await;
    }

    pub async fn app_state(&self, foreground: bool) {
        self.command(LinkCommand::AppState { foreground }).await;
    }

    /// 后台展示方接上或卸下了：应用在后台且链路在时重新上报设备状态。
    pub async fn device_state_changed(&self) {
        self.command(LinkCommand::DeviceStateChanged).await;
    }

    /// 推送唤醒：应用在后台、链路停着（托管、空闲、后台重连预算用完）时立即连上并补同步，`budget`
    /// 用完后回到原来的做法（托管的平台重新托管，保留链路的平台留着链路）。已有一次唤醒在跑时忽略；
    /// 前台时不起作用。只把命令交给状态机，不等建连。
    pub async fn wake(&self, budget: Duration) {
        self.command(LinkCommand::Wake {
            budget,
            source: WakeSource::Push,
            done: None,
        })
        .await;
    }

    /// 唤醒并等它：与 [`Self::wake`] 一样把链路拉起来，等到补完同步（`true`），或者预算用完、唤醒
    /// 没能开始（没有会话、没网、已终止）（`false`）。链路本来就在线时立即答 `true`。预算到了状态机
    /// 自己收尾；提前做完的调用方用 [`Self::end_wake`] 收尾。
    pub async fn wake_until_ready(&self, source: WakeSource, budget: Duration) -> bool {
        let (done, rx) = oneshot::channel();
        self.command(LinkCommand::Wake {
            budget,
            source,
            done: Some(done),
        })
        .await;
        matches!(timeout(budget, rx).await, Ok(Ok(true)))
    }

    /// 平台闹钟叫醒了设备（`lifecycle.wake`，应用在后台）：心跳到期就验活当前链路，链路不在就像
    /// [`Self::wake`] 那样连上并补同步；最晚 `budget`（不超过 30 秒）用完时答复。前台、托管的平台、
    /// 没有可用的会话时立即答复，不给下次唤醒的时长。
    pub async fn alarm_wake(&self, budget: Duration) -> WakeResult {
        let (reply, rx) = oneshot::channel();
        self.command(LinkCommand::Alarm { budget, reply }).await;
        rx.await.unwrap_or_default()
    }

    /// 提前结束唤醒：应用还在后台时回到原来的做法（托管的平台把链路交回推送通道后关掉，保留链路的
    /// 平台不动）。前台时什么都不做。
    pub async fn end_wake(&self) {
        self.command(LinkCommand::EndWake).await;
    }

    /// 进后台（[`Self::app_state`] 报了后台）之后调用。托管的平台等交接收尾才返回：交接完并关掉
    /// 连接、用户回来放弃了交接，或根本没有可交接的连接；宿主据此恰好持有这么久的后台执行。交接
    /// 每一步都有时限，这里再兜一个总时限。其它平台立即返回。
    pub async fn parking_settled(&self) {
        if !self.parks {
            return;
        }
        let (reply, rx) = oneshot::channel();
        self.command(LinkCommand::ParkingSettled { reply }).await;
        if timeout(PARKING_SETTLE_CAP, rx).await.is_err() {
            tracing::warn!("the hand-over did not settle in time; returning anyway");
        }
    }

    pub fn status(&self) -> ConnectionStatus {
        (**self.status.load()).clone()
    }

    pub(crate) fn status_snapshot(&self) -> Arc<ArcSwap<ConnectionStatus>> {
        self.status.clone()
    }

    pub fn sdk_state(&self) -> SdkState {
        self.status.load().sdk_state()
    }
}
