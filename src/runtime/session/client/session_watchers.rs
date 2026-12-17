use std::time::Duration;

use futures::StreamExt;

use crate::CoreSdkError;
use crate::domain::SdkState;
use crate::domain::link::port::Clock;
use crate::domain::sync::model::SyncRunContext;
use crate::error::{ErrorCode, Result};
use crate::events::{ConnectionEvent, ConnectionEventType, EventBus, SdkEvent, SdkEventType};
use crate::runtime::executor::delay;
use crate::runtime::link::{ConnectToken, LinkTokenSource};
use crate::runtime::session::credentials::{AccessTokenIssuer, jwt_exp_secs};

use super::{ClientRuntime, WeakClientRuntime, spawn_im_background};

/// 建连前令牌在这么多秒内到期就先换新（按服务端时钟判断）。
const CONNECT_TOKEN_REFRESH_LEAD_SECS: u64 = 30;
/// 宿主续期回调（[`crate::domain::ConnectTokenRefresher`]）的最长等待。
const HOST_TOKEN_RENEWAL_TIMEOUT: Duration = Duration::from_secs(20);

/// 会话给链路状态机的令牌来源：只认自己那一代会话，会话结束后什么也不给。
pub(crate) struct SessionTokens {
    client: WeakClientRuntime,
    generation: u64,
}

impl SessionTokens {
    pub(crate) fn new(client: &ClientRuntime, generation: u64) -> Self {
        Self {
            client: client.downgrade(),
            generation,
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl LinkTokenSource for SessionTokens {
    async fn token_for_connect(&self) -> ConnectToken {
        match self.client.upgrade() {
            Some(client) => client.token_for_connect(self.generation).await,
            None => ConnectToken::Unavailable,
        }
    }

    async fn renew_after_rejection(&self, rejected: &str) -> ConnectToken {
        match self.client.upgrade() {
            Some(client) => client.renew_connect_token(self.generation, rejected).await,
            None => ConnectToken::Unavailable,
        }
    }
}

impl ClientRuntime {
    /// 会话期间按连接状态维护状态快照（同步读路径用）。会话结束（登出、断开、重新登录、客户端销毁）
    /// 时立即收手。
    ///
    /// 每次连上都在后台对账一次推送：通道能不能投递可能在断线期间变了，触达计划跟着变。
    pub(super) fn spawn_state_snapshot_watcher(&self, generation: u64, bus: EventBus) {
        let client = self.downgrade();
        let session_end = self.session_end_watch(generation);
        // 只订连接状态：总线不必为本订阅者深克隆消息批等热事件。
        let mut rx =
            bus.subscribe_event_type(SdkEventType::Connection(ConnectionEventType::Status));
        spawn_im_background(async move {
            let mut ready = false;
            loop {
                let event = tokio::select! {
                    event = rx.recv() => match event {
                        Ok(ev) => ev,
                        Err(_) => break,
                    },
                    () = session_end.ended() => break,
                };
                let Some(client) = client.upgrade() else {
                    break;
                };
                let current = client.device.inner.read().await;
                if current.session_generation != generation {
                    break;
                }
                if let SdkEvent::Connection(ConnectionEvent::Status(status)) = event {
                    let state = status.sdk_state();
                    client.store_state_snapshot(state);
                    let was_ready = std::mem::replace(&mut ready, state == SdkState::Ready);
                    if ready && !was_ready {
                        client.reconcile_push_in_background();
                    }
                }
            }
            tracing::debug!(
                session_generation = generation,
                "SDK state snapshot watcher stopped"
            );
        });
    }

    /// 会话期间把服务端时钟估计的发布（[`crate::runtime::link::server_clock::ServerClock::watch`]）转成
    /// `connection.server_clock` 事件：会话开始时已有估计就先发一次。会话结束时收手。
    pub(super) fn spawn_server_clock_watcher(
        &self,
        generation: u64,
        clock: crate::runtime::link::server_clock::ServerClock,
    ) {
        let mut updates = clock.watch();
        let client = self.downgrade();
        let session_end = self.session_end_watch(generation);
        spawn_im_background(async move {
            loop {
                let offset = tokio::select! {
                    update = updates.next() => match update {
                        Some(offset) => offset,
                        None => break,
                    },
                    () = session_end.ended() => break,
                };
                if let Some(offset_ms) = offset {
                    let Some(client) = client.upgrade() else {
                        break;
                    };
                    let current = client.device.inner.read().await;
                    let Some(engine) = current.engine.as_ref() else {
                        break;
                    };
                    if current.session_generation != generation {
                        break;
                    }
                    engine
                        .bus()
                        .publish(SdkEvent::Connection(ConnectionEvent::ServerClock {
                            offset_ms,
                        }));
                }
            }
            tracing::debug!(
                session_generation = generation,
                "SDK server clock watcher stopped"
            );
        });
    }

    pub(super) async fn sync_foreground_convergence_silent(&self, generation: u64) -> Result<()> {
        let (sync, user) = self.summary_sync_for(generation).await?;
        self.in_session_generation(
            generation,
            sync.sync_foreground_convergence(
                &user,
                SyncRunContext::silent_multidevice_private_data(),
            ),
        )
        .await
    }

    /// 建连前取令牌（链路每次尝试建连前调用）。
    ///
    /// - SDK 托管形态还没有令牌（刚登录）：先向网关签发。签发放在这里而不是登录时，离线冷启动的
    ///   链路才能照常起来、显示等网络，联网后先签发再握手。
    /// - 令牌按服务端时钟已临期（或读不出到期）就先换新——带着服务端已判过期的令牌去连只会被拒。
    ///   换新没走通时，令牌还没真过期就照常用它连；已经过期则按网络失败退避。
    /// - 宿主托管形态原样返回，续期只在网关明确拒绝之后（见 [`Self::renew_connect_token`]）。
    pub(super) async fn token_for_connect(&self, generation: u64) -> ConnectToken {
        let (token, user_id, provider, clock) = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return ConnectToken::Unavailable;
            }
            (
                g.connect_token
                    .clone()
                    .filter(|token| !token.trim().is_empty()),
                g.current_user_id.clone(),
                Self::access_token_issuer_from_inner(&g),
                server_clock_of(&g),
            )
        };
        let Some(token) = token else {
            let Some(user_id) = user_id else {
                return ConnectToken::Unavailable;
            };
            return match provider {
                Some(provider) => {
                    // 进程重启后的第一次建连（常是被推送在后台拉起、没有界面）：宿主安全存储里有这个
                    // 用户的刷新令牌就先凭它换；没有、或服务端已不认它，再签发。
                    if let Some(resumed) = self
                        .resume_with_stored_refresh_token(generation, &user_id, &provider)
                        .await
                    {
                        return resumed;
                    }
                    self.issue_via_gateway(generation, &user_id, &provider)
                        .await
                }
                // 联调：环境变量里的令牌。
                None => {
                    crate::runtime::assembler::account_config::resolve_connect_token(&user_id, None)
                        .map_or(ConnectToken::Unavailable, ConnectToken::Ready)
                }
            };
        };
        if let Some(provider) = provider
            && token_needs_refresh(&token, CONNECT_TOKEN_REFRESH_LEAD_SECS, &clock)
        {
            match self.refresh_tokens_via_gateway(generation, &provider).await {
                Ok(issued) => return ConnectToken::Ready(issued.token),
                Err(err) if token_needs_refresh(&token, 0, &clock) && !is_auth_failure(&err) => {
                    tracing::warn!(%err, "the connect token expired and could not be renewed; retrying with backoff");
                    return ConnectToken::Unreachable(as_network_failure(err));
                }
                Err(err) => {
                    tracing::warn!(%err, "token refresh before connect failed; connecting with the current token");
                }
            }
        }
        if self.device.inner.read().await.session_generation == generation {
            ConnectToken::Ready(token)
        } else {
            ConnectToken::Unavailable
        }
    }

    /// SDK 托管形态登录后的第一枚令牌：向网关签发，记下接入令牌与刷新令牌，并给共享 HTTP 带上它。
    async fn issue_via_gateway(
        &self,
        generation: u64,
        user_id: &str,
        provider: &AccessTokenIssuer,
    ) -> ConnectToken {
        let issued = match provider.issue(user_id).await {
            Ok(issued) => issued,
            Err(err) if is_auth_failure(&err) => {
                tracing::warn!(%err, "the gateway refused to issue a connect token");
                return ConnectToken::Unavailable;
            }
            Err(err) => {
                tracing::warn!(%err, "issuing a connect token failed; retrying with backoff");
                return ConnectToken::Unreachable(as_network_failure(err));
            }
        };
        tracing::info!(
            user_id,
            expires_at = issued.expires_at,
            has_refresh = issued.refresh_token.is_some(),
            "access token issued by gateway"
        );
        if self
            .install_issued_tokens(generation, &issued, true)
            .await
            .is_err()
        {
            return ConnectToken::Unavailable;
        }
        ConnectToken::Ready(issued.token)
    }

    /// 凭宿主安全存储里的刷新令牌换出连接令牌（进程重启后的无界面恢复）。
    ///
    /// 没有保管处、没存着、或服务端以鉴权原因拒绝了它（同时删掉它）时返回 `None`，由调用方改为签发；
    /// 网关没答复时按网络失败交给链路退避。
    async fn resume_with_stored_refresh_token(
        &self,
        generation: u64,
        user_id: &str,
        provider: &AccessTokenIssuer,
    ) -> Option<ConnectToken> {
        let vault = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return Some(ConnectToken::Unavailable);
            }
            g.refresh_token_vault.clone()?
        };
        let stored = vault.load(user_id).await?;
        {
            let mut g = self.device.inner.write().await;
            if g.session_generation != generation {
                return Some(ConnectToken::Unavailable);
            }
            g.refresh_token = Some(stored);
        }
        match self.refresh_tokens_via_gateway(generation, provider).await {
            Ok(issued) => {
                tracing::info!(
                    user_id,
                    expires_at = issued.expires_at,
                    "connect token resumed from the stored refresh token"
                );
                Some(ConnectToken::Ready(issued.token))
            }
            Err(err) if is_auth_failure(&err) => {
                tracing::warn!(%err, "the stored refresh token was refused; issuing a new token");
                let mut g = self.device.inner.write().await;
                if g.session_generation != generation {
                    return Some(ConnectToken::Unavailable);
                }
                vault.clear(user_id).await;
                g.refresh_token = None;
                None
            }
            Err(err) => {
                tracing::warn!(%err, "resuming with the stored refresh token failed; retrying with backoff");
                Some(ConnectToken::Unreachable(as_network_failure(err)))
            }
        }
    }

    /// 网关以鉴权原因拒绝了 `rejected`：续期一次。SDK 托管形态走刷新令牌向网关换新；宿主托管形态
    /// 问宿主装的续期回调。拿到的令牌与 `rejected` 不同才算换到——和被拒的那枚比，而不是和写回时的比：
    /// 宿主刷新成功后往往另起任务把新令牌推进来（update_access_token），它可能抢先写入。
    ///
    /// 只有网关明确拒绝刷新（鉴权失败）才算会话失效；网关没答复或答了服务不可用是一次网络失败，
    /// 链路退避后再续期，不能当成过期把用户登出。
    pub(super) async fn renew_connect_token(
        &self,
        generation: u64,
        rejected: &str,
    ) -> ConnectToken {
        let sdk_managed = Self::sdk_auth_from_inner(&*self.device.inner.read().await).is_some();
        if !sdk_managed {
            return self.renew_host_connect_token(generation, rejected).await;
        }
        let Some(provider) = self.access_token_issuer().await else {
            return ConnectToken::Unavailable;
        };
        match self.refresh_tokens_via_gateway(generation, &provider).await {
            Ok(issued) if issued.token != rejected => ConnectToken::Ready(issued.token),
            Ok(_) => ConnectToken::Unavailable,
            Err(err) if is_auth_failure(&err) => {
                tracing::warn!(%err, "the gateway refused to renew the connect token");
                ConnectToken::Unavailable
            }
            Err(err) => {
                tracing::warn!(%err, "renewing the connect token failed; retrying with backoff");
                ConnectToken::Unreachable(as_network_failure(err))
            }
        }
    }

    /// A push may already have replaced the rejected credential, or win while the host is busy.
    async fn renew_host_connect_token(&self, generation: u64, rejected: &str) -> ConnectToken {
        let newer = |current: Option<&str>| {
            current
                .filter(|token| !token.is_empty() && *token != rejected)
                .map(|token| ConnectToken::Ready(token.to_owned()))
        };
        let refresher = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return ConnectToken::Unavailable;
            }
            if let Some(token) = newer(g.connect_token.as_deref()) {
                return token;
            }
            let Some(refresher) = g.connect_token_refresher.clone() else {
                return ConnectToken::Unavailable;
            };
            refresher
        };
        let response = crate::runtime::executor::timeout(
            HOST_TOKEN_RENEWAL_TIMEOUT,
            refresher.refresh_connect_token(),
        )
        .await;
        let mut g = self.device.inner.write().await;
        if g.session_generation != generation {
            return ConnectToken::Unavailable;
        }
        if let Some(token) = newer(g.connect_token.as_deref()) {
            return token;
        }
        match response {
            Ok(None) => ConnectToken::Unavailable,
            Ok(Some(token)) if token.trim().is_empty() => ConnectToken::Unavailable,
            Ok(Some(token)) if token.trim() != rejected => {
                let fresh = token.trim().to_owned();
                g.connect_token = Some(fresh.clone());
                ConnectToken::Ready(fresh)
            }
            // 宿主这次没换到（冷却中等）：退避后再取。不是网关的故障，不报 serviceUnavailable。
            Ok(Some(_)) => ConnectToken::Unreachable(CoreSdkError::localized(
                ErrorCode::ConnectionFailed,
                "host renewal has not replaced the rejected credential yet",
            )),
            Err(_) => ConnectToken::Unreachable(CoreSdkError::localized(
                ErrorCode::NetworkUnreachable,
                "host connect token renewal timed out",
            )),
        }
    }

    /// SDK 托管形态下的网关签发器；应用托管（显式 token）时为 `None`。
    pub(super) async fn access_token_issuer(&self) -> Option<AccessTokenIssuer> {
        let g = self.device.inner.read().await;
        Self::access_token_issuer_from_inner(&g)
    }

    /// SDK 托管连接令牌的配置（构建期配置叠 init 覆盖项）；`None` 表示令牌由宿主给。
    pub(super) fn sdk_auth_from_inner(
        g: &super::IMClientInner,
    ) -> Option<crate::domain::config::SdkAuthConfig> {
        match (g.sdk_config.as_ref(), g.configured_config.as_ref()) {
            (Some(overlay), _) if overlay.auth.is_some() => overlay.auth.clone(),
            (_, Some(configured)) => configured.auth.clone(),
            _ => None,
        }
    }

    /// 连接令牌签发与续期使用当前 `endpoints.baseUrl` 和部署的信任根。
    pub(super) fn access_token_issuer_from_inner(
        g: &super::IMClientInner,
    ) -> Option<AccessTokenIssuer> {
        use crate::infrastructure::transport::http::{HttpClient, HttpRequestContext};

        let auth = Self::sdk_auth_from_inner(g)?;
        let path = match auth.token_path() {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!(%error, "SDK-managed tokens are misconfigured");
                return None;
            }
        };
        let access = g.connection.clone()?;
        let router = access
            .http_router(crate::infrastructure::transport::http::router::CoreHttpService::CoreApi);
        let context = std::sync::Arc::new(HttpRequestContext::new());
        #[cfg(not(target_arch = "wasm32"))]
        let http = {
            let config = crate::runtime::assembler::account_config::merge_sdk_config_onto(
                g.configured_config.clone().unwrap_or_default(),
                g.sdk_config.as_ref(),
            );
            HttpClient::routed(router, context, config.core_tls_config())
        };
        #[cfg(target_arch = "wasm32")]
        let http = HttpClient::routed(router, context);
        Some(AccessTokenIssuer::new(
            http,
            path,
            Some(Self::resolve_app_id(g)),
            g.sdk_config
                .as_ref()
                .and_then(|overlay| overlay.device_id.clone())
                .or_else(|| {
                    g.configured_config
                        .as_ref()
                        .and_then(|configured| configured.device_id.clone())
                }),
        ))
    }

    /// 向网关提交刷新凭据，成功后保存新接入令牌和轮换后的刷新凭据。
    pub(super) async fn refresh_tokens_via_gateway(
        &self,
        generation: u64,
        provider: &AccessTokenIssuer,
    ) -> Result<crate::runtime::session::credentials::IssuedAccessToken> {
        let refresh_token = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "session generation changed",
                ));
            }
            g.refresh_token.clone().ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::NotConnected, "no token to refresh")
            })?
        };
        let issued = provider.refresh(&refresh_token).await?;
        self.install_issued_tokens(generation, &issued, false)
            .await?;
        Ok(issued)
    }

    /// Publish a gateway response to the exact login that requested it. The
    /// gateway RPC has finished before taking this lock. The vault and HTTP
    /// context writes must finish before the next login can reuse either.
    async fn install_issued_tokens(
        &self,
        generation: u64,
        issued: &crate::runtime::session::credentials::IssuedAccessToken,
        initial: bool,
    ) -> Result<()> {
        let mut g = self.device.inner.write().await;
        if g.session_generation != generation {
            return Err(Self::not_connected());
        }
        let user = g.current_user_id.clone().ok_or_else(Self::not_connected)?;
        let app = Self::resolve_app_id(&g);
        if initial || issued.refresh_token.is_some() {
            g.refresh_token = issued.refresh_token.clone();
        }
        if let (Some(vault), Some(token)) = (&g.refresh_token_vault, &issued.refresh_token) {
            vault.save(&user, token).await;
        }
        if let Some(context) = &g.http_request_context {
            context.set_auth_context(issued.token.clone(), None).await;
            context.ensure_identity(&user, &app).await;
        }
        g.connect_token = Some(issued.token.clone());
        Ok(())
    }

    /// SDK 托管 token：到期前 `refresh_lead_secs` 秒换新并 `update_access_token`。
    /// 宿主托管形态（没配 `auth`）什么都不做——刷新是宿主的事。
    ///
    /// 会话结束（登出、断开、重新登录、终止会话、客户端销毁）时立即收手：此前它睡到下一次刷新
    /// （可能是几十分钟后）才发现世代已变，一直挂着。
    pub(super) fn spawn_token_refresh_watcher(&self, generation: u64) {
        let client = self.downgrade();
        let session_end = self.session_end_watch(generation);
        spawn_im_background(async move {
            'watcher: loop {
                let Some(c) = client.upgrade() else { break };
                if !c.is_generation_current(generation).await {
                    break;
                }
                let (provider, token, lead_secs, clock) = {
                    let g = c.device.inner.read().await;
                    let provider = Self::access_token_issuer_from_inner(&g);
                    let lead = Self::sdk_auth_from_inner(&g)
                        .map(|auth| auth.refresh_lead().as_secs())
                        .unwrap_or(crate::domain::config::SdkAuthConfig::DEFAULT_REFRESH_LEAD_SECS);
                    (provider, g.connect_token.clone(), lead, server_clock_of(&g))
                };
                let Some(provider) = provider else {
                    break;
                };
                let Some(token) = token else {
                    // 还没签发（链路在等网络或在退避）：签发由链路建连前完成，稍后再看。
                    drop(c);
                    tokio::select! {
                        () = delay(Duration::from_secs(5)) => {}
                        () = session_end.ended() => break 'watcher,
                    }
                    continue;
                };
                let wait_secs = token_refresh_wait_secs(&token, lead_secs, &clock);
                drop(c);
                tokio::select! {
                    () = delay(Duration::from_secs(wait_secs.max(5))) => {}
                    () = session_end.ended() => break 'watcher,
                }
                let Some(c) = client.upgrade() else { break };
                if !c.is_generation_current(generation).await {
                    break;
                }
                let result = session_end
                    .run(c.refresh_tokens_via_gateway(generation, &provider))
                    .await;
                if session_end.is_ended() {
                    break;
                }
                match result {
                    Ok(issued) => {
                        tracing::info!(
                            expires_at = issued.expires_at,
                            rotated_refresh = issued.refresh_token.is_some(),
                            "access token refreshed via gateway (refresh-token grant)"
                        );
                    }
                    Err(err) => {
                        // 网关暂时不可达：一分钟后再试；真正过期时 TOKEN_EXPIRED 路径还会兜底。
                        tracing::warn!(%err, "scheduled token refresh failed; retrying in 60s");
                        drop(c);
                        tokio::select! {
                            () = delay(Duration::from_secs(60)) => {}
                            () = session_end.ended() => break 'watcher,
                        }
                    }
                }
            }
            tracing::debug!(
                session_generation = generation,
                "SDK token refresh watcher stopped"
            );
        });
    }

    pub(super) async fn is_generation_current(&self, generation: u64) -> bool {
        self.load_session_generation_snapshot() == generation
    }
}

/// The server clock estimate of the session's engine; without an engine, an
/// empty estimate (the device clock).
pub(super) fn server_clock_of(
    inner: &super::IMClientInner,
) -> crate::runtime::link::server_clock::ServerClock {
    inner
        .engine
        .as_ref()
        .map(|engine| engine.server_clock().clone())
        .unwrap_or_default()
}

/// Whether `token` expires within `lead_secs`. Its `exp` is the server's
/// clock, so it is compared with the server time estimate: a device clock
/// running ahead would otherwise refresh every token on arrival.
pub(super) fn token_needs_refresh(
    token: &str,
    lead_secs: u64,
    clock: &crate::runtime::link::server_clock::ServerClock,
) -> bool {
    jwt_exp_secs(token).is_some_and(|exp| exp <= clock.now_secs() + lead_secs)
}

/// How long the refresh watcher sleeps before refreshing `token`: until
/// `lead_secs` before its `exp`, on the server clock (a device clock ahead of
/// the server by more than the token's lifetime would otherwise refresh it
/// every few seconds). A token without a readable `exp` is looked at again
/// in ten minutes (the app may have replaced it).
fn token_refresh_wait_secs(
    token: &str,
    lead_secs: u64,
    clock: &crate::runtime::link::server_clock::ServerClock,
) -> u64 {
    match jwt_exp_secs(token) {
        Some(exp) => exp
            .saturating_sub(lead_secs)
            .saturating_sub(clock.now_secs()),
        None => 600,
    }
}

/// 网关明确拒绝（401/403、签发被拒）：重试无益，需要用户动作。
fn is_auth_failure(error: &CoreSdkError) -> bool {
    error.code() == Some(ErrorCode::AuthenticationFailed)
}

/// 拿令牌没走通，交给链路当一次网络失败：网关根本没答复时就是 `NETWORK_UNREACHABLE`，
/// 网关答了（服务不可用等）保留原样。
fn as_network_failure(error: CoreSdkError) -> CoreSdkError {
    match error.code() {
        Some(ErrorCode::ServiceUnavailable | ErrorCode::NetworkUnreachable) => error,
        _ => CoreSdkError::localized(ErrorCode::NetworkUnreachable, error.to_string()),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/session/client/session_watchers/token_refresh_tests.rs"]
mod token_refresh_tests;
