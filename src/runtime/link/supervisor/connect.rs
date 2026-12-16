//! Link attempts, handshake outcomes and retry scheduling for the supervisor.

use flare_im_transport::client::link::{ConnectFailure, ConnectReport};
use flare_im_transport::config_types::TransportProtocol;

use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::domain::link::model::{LinkTarget, OpenRequest};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::executor::spawn_background;

use super::super::connection::{ProtocolMode, now_ms};
use super::super::driver::{LinkUp, boxed};
use super::super::failover::{
    CONNECTION_BACKOFF, RejectionKind, RetryContext, classify_rejection, duration_ms, plan_retry,
};
use super::super::heartbeat_learning::{learned_heartbeat, upper_bound_sec};
use super::super::liveness::{connect_timeout, probe_window};
use super::super::status::{ActionRequiredReason, LinkPhase, RetryReason, SwitchReason};
use super::super::token::ConnectToken;
use super::{
    LiveLink, MAINTENANCE_INTERVAL_MS, OpResult, Refusal, Round, Supervisor, action_error, unit,
};

impl Supervisor {
    // ---------------------------------------------------------------- 一轮建连

    pub(super) fn begin_round(&mut self) {
        if self.session.is_none() {
            return;
        }
        if !self.foreground {
            self.background_rounds = self.background_rounds.saturating_add(1);
        }
        self.retry_at = None;
        self.op = None;
        // 新的一轮取代上一条连接，连同它没做完的托管交接。
        self.hand_over = None;
        self.round = Some(Round {
            token: None,
            attempted: false,
            last_error: None,
            refusal: None,
        });
        // 这一轮在本次恢复里是第几轮：整轮（取令牌、建连、续期）都报同一个数。
        self.facts.attempt = self.failed_rounds + 1;
        self.facts.next_retry_at = None;
        self.set_phase(LinkPhase::Resolving);
        self.continue_round();
    }

    fn continue_round(&mut self) {
        if self.session.is_none() {
            return;
        }
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if self
            .round
            .as_ref()
            .is_some_and(|round| round.token.is_none())
        {
            let tokens = session.tokens.clone();
            self.op = Some(boxed(async move {
                OpResult::Token(tokens.token_for_connect().await)
            }));
            return;
        }
        self.next_attempt();
    }

    fn next_attempt(&mut self) {
        let Some(user_id) = self.session.as_ref().map(|session| session.user_id.clone()) else {
            return;
        };
        let Some(round) = self.round.as_mut() else {
            return;
        };
        let Some(token) = round.token.clone() else {
            return;
        };
        let Ok(store) = self.connection.endpoint_store() else {
            return;
        };
        let protocols = link_protocols(
            self.connection.protocol_mode(),
            self.foreground,
            &store.snapshot().endpoints,
            cfg!(all(feature = "quic", not(target_arch = "wasm32"))),
        );
        let quic_first = protocols[0].0 == TransportProtocol::QUIC;
        self.facts.protocol = Some(if quic_first { "quic" } else { "ws" }.into());
        let policy = self.connection.link_policy();
        let heartbeat = if self.learns_heartbeat() {
            learned_heartbeat(
                &self.connection.heartbeat_learning,
                policy.heartbeat,
                self.connection.net(),
                now_ms(),
            )
        } else {
            policy.heartbeat
        };
        let rtt = self.connection.rtt.get();
        let target = LinkTarget {
            protocols,
            stagger: policy.race_stagger,
            connect_timeout: connect_timeout(rtt, self.failed_rounds),
            probe_timeout: probe_window(rtt),
            heartbeat,
        };
        self.open_target(user_id, token, target);
    }

    fn open_target(&mut self, user_id: String, token: String, target: LinkTarget) {
        if let Some(round) = &mut self.round {
            round.attempted = true;
        }
        let epoch = self.epoch.advance();
        let driver = self.driver.clone();
        let request = OpenRequest {
            epoch,
            user_id,
            token,
            target: target.clone(),
            foreground: self.foreground,
            device_state: self.device_state(),
        };
        self.op = Some(boxed(async move {
            let result = Box::new(driver.open(request).await);
            OpResult::Opened {
                epoch,
                target,
                result,
            }
        }));
        self.set_phase(LinkPhase::Connecting);
    }

    pub(super) async fn apply_endpoints(
        &mut self,
        endpoints: CoreEndpoints,
    ) -> Result<EndpointUpdate> {
        let store = self.connection.endpoint_store()?;
        let before = store.snapshot();
        let transport_changed = before.endpoints.transport_changed(&endpoints);
        if !transport_changed
            || self.session.is_none()
            || self.phase == LinkPhase::Terminated
            || before.revision == u32::MAX
        {
            let result = self.connection.replace_endpoints(endpoints)?;
            self.publish();
            return Ok(result);
        }
        // Retire the connection before exposing the new group to HTTP/auth.
        // This also invalidates a handshake that is still in progress.
        let parked = self.phase == LinkPhase::Parked;
        self.epoch.advance();
        self.op = None;
        self.hand_over = None;
        self.round = None;
        self.retry_at = None;
        self.next_maintenance = None;
        self.degraded_until = None;
        self.outbox_held = false;
        self.offline_grace_until = None;
        if self.live.take().is_some() {
            self.link_lost_at = Some(now_ms());
        }

        self.driver.link_down().await;
        self.driver.close().await;
        let update = self.connection.replace_endpoints(endpoints)?;
        self.backoff.reset();
        self.failed_rounds = 0;
        self.facts.next_retry_at = None;
        self.facts.protocol = None;
        self.facts.rtt_ms = None;
        self.facts.switch_reason = Some(SwitchReason::Manual);
        if parked {
            self.publish();
        } else if self.network_available && !self.stops_unattended_retry() {
            self.begin_round();
        } else if !self.network_available {
            self.answer_start(Ok(()));
            self.set_phase(LinkPhase::Suspended);
        }
        Ok(update)
    }

    fn round_exhausted(&mut self) {
        let round = self.round.take();
        let refusal = round.as_ref().and_then(|round| round.refusal);
        self.facts.retry_reason = match refusal {
            Some(refusal) => Some(refusal.reason),
            None => round
                .as_ref()
                .filter(|round| round.attempted)
                .map(|_| RetryReason::TransportUnavailable),
        };
        let last_error = round.and_then(|round| round.last_error).unwrap_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConnectionFailed,
                "the transport is currently unavailable",
            )
        });
        // 链路保留会话、按退避重试：首轮的失败不报给登录（它会自己恢复），只记日志与状态。
        tracing::info!(error = %last_error, "connect round failed; the link keeps the session and retries");
        debug_assert!(
            crate::error::link_keeps_session(&last_error),
            "a failure the link retries must be in the recoverable set: {last_error}"
        );
        self.answer_start(Ok(()));
        self.failed_rounds += 1;
        self.schedule_retry(
            refusal
                .and_then(|refusal| refusal.retry_after_ms)
                .map(|wait| (wait, wait)),
        );
    }

    /// 前台有消息进了发件箱而链路停在退避里：用户在等这条消息，不等原定的时刻，立即开一轮。不重置
    /// 退避与轮数，这一轮再失败照常等更久。服务端明确给出故障时（Recovering）照它的节奏等。
    pub(super) fn on_outbox_waiting(&mut self) {
        if self.foreground && self.phase == LinkPhase::Backoff {
            tracing::info!("a message is waiting in the outbox; reconnecting now");
            self.begin_round();
        }
    }

    /// 按退避安排下一轮（去相关抖动，考虑服务端窗口）。`facts.retry_reason` 是服务端故障时进
    /// Recovering（对外 serviceUnavailable），否则 Backoff（对外 reconnecting）。
    pub(super) fn schedule_retry(&mut self, server_window_ms: Option<(u64, u64)>) {
        if self.stops_unattended_retry() {
            return;
        }
        let plan = plan_retry(
            &mut self.backoff,
            &CONNECTION_BACKOFF,
            RetryContext {
                foreground: self.foreground,
                server_fault: self
                    .facts
                    .retry_reason
                    .is_some_and(RetryReason::is_server_fault),
                server_window_ms,
                now_ms: now_ms(),
            },
            unit(),
            unit(),
        );
        self.retry_at = Some(plan.at_ms);
        self.facts.attempt = self.failed_rounds;
        self.facts.next_retry_at = Some(plan.at_ms);
        self.set_phase(plan.phase);
    }

    // ---------------------------------------------------------------- 异步操作完成

    pub(super) async fn on_op(&mut self, result: OpResult) {
        match result {
            OpResult::Token(ConnectToken::Ready(token)) => {
                if let Some(round) = self.round.as_mut() {
                    round.token = Some(token);
                }
                self.next_attempt();
            }
            OpResult::Token(ConnectToken::Unreachable(error)) => {
                // 签发或换新令牌没走通：网关答了错误是服务端故障，没答复是网络问题；都退避后下一轮再取。
                tracing::warn!(%error, "no connect token yet; retrying with backoff");
                self.note_token_failure(error);
                self.round_exhausted();
            }
            OpResult::Token(ConnectToken::Unavailable) => {
                self.terminate(ActionRequiredReason::Expired).await
            }
            OpResult::Renewed(ConnectToken::Ready(token)) => {
                tracing::info!("connect token renewed after the gateway rejected it; reconnecting");
                if let Some(round) = self.round.as_mut() {
                    round.token = Some(token);
                }
                self.next_attempt();
            }
            OpResult::Renewed(ConnectToken::Unreachable(error)) => {
                // 续期请求没走通（网络或服务暂不可用）：会话还在，退避后再连，被拒时允许再续一次。
                tracing::warn!(%error, "connect token renewal unreachable; retrying with backoff");
                if let Some(session) = self.session.as_mut() {
                    session.auth_renewed = false;
                }
                self.note_token_failure(error);
                self.round_exhausted();
            }
            OpResult::Renewed(ConnectToken::Unavailable) => {
                self.terminate(ActionRequiredReason::Expired).await
            }
            OpResult::Opened {
                epoch,
                target,
                result,
            } => {
                if !self.epoch.is_current(epoch) {
                    return;
                }
                match *result {
                    Ok(report) => self.on_connected(epoch, target, report).await,
                    Err(failure) => self.on_attempt_failed(failure).await,
                }
            }
            OpResult::Synced { epoch } => {
                if self.live.as_ref().is_some_and(|live| live.epoch == epoch) {
                    self.on_ready();
                }
            }
        }
    }

    async fn on_connected(&mut self, epoch: u64, target: LinkTarget, report: ConnectReport) {
        if let Some(server_time_ms) = report.ack.server_time_ms {
            self.driver.observe_server_time(server_time_ms);
        }
        let protocol = if report.protocol == TransportProtocol::QUIC {
            "quic"
        } else {
            "ws"
        };
        tracing::info!(
            protocol,
            handshake_ms = duration_ms(report.handshake),
            gateway = ?report.ack.gateway_id,
            "link established"
        );
        self.live = Some(LiveLink {
            epoch,
            syncing: true,
        });
        // 后台心跳学习从这条连接建连时的节奏开始计，只在 WebSocket 链路上学，上限按服务端声明的。
        let learns = self.learns_heartbeat() && report.protocol == TransportProtocol::WebSocket;
        let policy = self.connection.link_policy().heartbeat;
        let capped = self.heartbeat.begin(
            epoch,
            self.connection.net(),
            target.heartbeat,
            target.probe_timeout,
            u32::try_from(policy.background_interval.as_secs()).unwrap_or(u32::MAX),
            learns.then(|| upper_bound_sec(report.ack.max_heartbeat_interval_sec)),
            now_ms(),
        );
        // 握手要好几个往返（实验台两个，真实网络四五个）：取一半作样本，慢链路上验活窗口跟着放宽。
        self.connection.rtt.observe(report.handshake / 2);
        let probed = self
            .heartbeat
            .set_probe_timeout(probe_window(self.connection.rtt.get()));
        // 后台间隔退到了这条连接的上限、或验活窗口变了：一次交给连接。
        if let Some(heartbeat) = probed.or(capped) {
            self.retune_heartbeat(heartbeat);
        }
        self.round = None;
        self.retry_at = None;
        self.facts.protocol = Some(protocol.to_owned());
        self.facts.rtt_ms = Some(duration_ms(report.handshake));
        self.last_rtt = None;
        self.facts.next_retry_at = None;
        self.background_rounds = 0;
        self.set_phase(LinkPhase::Syncing);
        self.answer_start(Ok(()));
        // CONNECT 里只带状态本身，而且是发起建连那一刻的：连上后按此刻的状态完整报一次（含角标、
        // 心跳间隔）。
        self.report_device_state();
        let up = match self.session.as_ref() {
            Some(session) if session.online_once => LinkUp::Reconnected {
                lost_at_ms: self.link_lost_at.take(),
            },
            _ => LinkUp::First,
        };
        if self.network_available {
            self.driver.resume_outbox().await;
        } else {
            // 设备报告没有网络却连上了（挂起时点了重试）：网络回来再恢复发件箱。
            self.outbox_held = true;
        }
        let driver = self.driver.clone();
        self.op = Some(boxed(async move {
            let ready = driver.link_up(up).await;
            ready.await;
            OpResult::Synced { epoch }
        }));
    }

    fn on_ready(&mut self) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.syncing = false;
        if let Some(session) = self.session.as_mut() {
            session.online_once = true;
            session.auth_renewed = false;
        }
        self.backoff.reset();
        self.failed_rounds = 0;
        self.facts.was_online = true;
        self.facts.attempt = 0;
        self.facts.switch_reason = None;
        self.next_maintenance = Some(now_ms() + MAINTENANCE_INTERVAL_MS);
        self.set_phase(
            if !self.network_available && self.offline_grace_until.is_none() {
                // 补同步在「网络不可用」之后才收尾：仍在等网络，发件箱保持暂停，网络回来再放开。
                LinkPhase::Suspended
            } else if self.degraded_until.is_some() {
                LinkPhase::Degraded
            } else {
                LinkPhase::Ready
            },
        );
        // 唤醒（后台刷新、推送、闹钟）等的就是这一刻：连上并补完了同步。
        self.alarm.heard(now_ms());
        self.answer_wake(true);
    }

    async fn on_attempt_failed(&mut self, failure: ConnectFailure) {
        let error = connect_error(&failure);
        tracing::warn!(%error, "connect attempt failed");
        if let Some(round) = self.round.as_mut() {
            round.last_error = Some(error);
        }
        if let Some(rejection) = failure.rejection() {
            match classify_rejection(rejection) {
                RejectionKind::Overloaded { retry_after_ms } => {
                    self.refuse_round(RetryReason::Overloaded, retry_after_ms);
                }
                RejectionKind::Unavailable => self.refuse_round(RetryReason::Unavailable, None),
                RejectionKind::Auth => {
                    let rejected = self.round.as_ref().and_then(|round| round.token.clone());
                    let renewal = match (self.session.as_mut(), rejected) {
                        (Some(session), Some(rejected)) if !session.auth_renewed => {
                            session.auth_renewed = true;
                            Some((session.tokens.clone(), rejected))
                        }
                        _ => None,
                    };
                    match renewal {
                        Some((tokens, rejected)) => {
                            self.set_phase(LinkPhase::Authenticating);
                            self.op = Some(boxed(async move {
                                OpResult::Renewed(tokens.renew_after_rejection(&rejected).await)
                            }));
                        }
                        None => self.terminate(ActionRequiredReason::Expired).await,
                    }
                    return;
                }
                RejectionKind::Terminal(reason) => {
                    self.terminate(reason).await;
                    return;
                }
                RejectionKind::Retry => {}
            }
        }
        self.round_exhausted();
    }

    /// 服务端明确拒绝了这一轮（过载、暂时放不了行）：这一轮按服务端故障收尾。
    fn refuse_round(&mut self, reason: RetryReason, retry_after_ms: Option<u64>) {
        if let Some(round) = self.round.as_mut() {
            round.refusal = Some(Refusal {
                reason,
                retry_after_ms,
            });
        }
    }

    /// 取令牌没走通：网关答了错误（服务不可用、过载）是服务端故障，其余按网络问题。
    fn note_token_failure(&mut self, error: CoreSdkError) {
        let refused = matches!(
            error.code(),
            Some(ErrorCode::ServiceUnavailable | ErrorCode::Overloaded)
        );
        if refused {
            self.refuse_round(RetryReason::Unavailable, None);
        }
        if let Some(round) = self.round.as_mut() {
            round.last_error = Some(error);
        }
    }

    pub(super) async fn terminate(&mut self, reason: ActionRequiredReason) {
        tracing::warn!(
            reason = reason.as_str(),
            "link terminated; only a user action can recover"
        );
        self.epoch.advance();
        self.op = None;
        self.hand_over = None;
        self.wake_until = None;
        self.answer_wake(false);
        self.heartbeat.clear();
        self.round = None;
        self.retry_at = None;
        self.degraded_until = None;
        self.next_maintenance = None;
        self.live = None;

        self.driver.close().await;
        self.driver.link_down().await;
        self.answer_start(Err(action_error(reason)));
        self.facts.action_reason = Some(reason);
        self.set_phase(LinkPhase::Terminated);
    }
}

/// 这一轮按什么顺序试哪些协议（第一个立即发起）。竞速模式下后台发起的新连接只用 WebSocket：后台
/// 心跳只在 TCP 上学，UDP 映射也更容易在后台被回收；前台照旧 QUIC 优先竞速。`quic_built` 是这个
/// 构建带不带 QUIC。
pub(super) fn link_protocols(
    mode: ProtocolMode,
    foreground: bool,
    endpoints: &CoreEndpoints,
    quic_built: bool,
) -> Vec<(TransportProtocol, String)> {
    let quic_allowed = match mode {
        ProtocolMode::Quic => true,
        ProtocolMode::Race => foreground,
        ProtocolMode::WebSocket => false,
    };
    let mut protocols = Vec::with_capacity(2);
    if quic_built
        && quic_allowed
        && let Some(url) = &endpoints.quic_url
    {
        protocols.push((TransportProtocol::QUIC, url.clone()));
    }
    if protocols.is_empty() || mode != ProtocolMode::Quic {
        protocols.push((
            TransportProtocol::WebSocket,
            endpoints.websocket_url.clone(),
        ));
    }
    protocols
}

/// 建连失败转成给宿主的错误：服务端明确拒绝的类别原样保留，其余是连不上。
pub(super) fn connect_error(failure: &ConnectFailure) -> CoreSdkError {
    let error = CoreSdkError::from(flare_im_transport::error::TransportError::from(
        failure.clone(),
    ));
    let code = match error.code() {
        Some(
            code @ (ErrorCode::AuthenticationFailed
            | ErrorCode::AuthenticationExpired
            | ErrorCode::AuthenticationInvalid
            | ErrorCode::TokenInvalid
            | ErrorCode::TokenExpired
            | ErrorCode::PermissionDenied
            | ErrorCode::ServiceUnavailable
            | ErrorCode::Overloaded
            | ErrorCode::UpgradeRequired
            | ErrorCode::ProtocolVersionMismatch
            | ErrorCode::ConnectionTimeout),
        ) => code,
        _ => ErrorCode::ConnectionFailed,
    };
    let error = CoreSdkError::localized(code, error.to_string());
    // 过载拒绝带着网关给的等待时间：宿主（OverloadedException 等）据此安排重试提示。
    match failure
        .rejection()
        .filter(|rejection| rejection.is_overloaded())
        .and_then(|rejection| rejection.retry_after_ms)
    {
        Some(retry_after_ms) => crate::error::retrying_after(error, retry_after_ms),
        None => error,
    }
}
