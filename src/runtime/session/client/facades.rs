use std::sync::Arc;

use serde_json::Value;

use crate::CoreSdkError;
use crate::application::commands::notification::NotificationHandlerRegistry;
use crate::domain::SdkState;
use crate::error::{ErrorCode, Result};
use crate::events::SessionEvents;
use crate::extension::capability::CapabilityDispatchResult;

use super::ClientRuntime;

impl ClientRuntime {
    /// 读取 SDK 当前连接状态快照（FSM 驱动）。
    ///
    /// 锁竞争或引擎暂时被连接/重连流程取出时，返回句柄级状态快照。
    pub fn state(&self) -> SdkState {
        match self.device.inner.try_read() {
            Ok(g) => match g.engine.as_ref() {
                Some(engine) => {
                    let state = engine.state();
                    self.store_state_snapshot(state);
                    state
                }
                None => self.load_state_snapshot(),
            },
            Err(_) => self.load_state_snapshot(),
        }
    }

    /// 当前 IM 连接使用的 access token（与 WebSocket 鉴权一致）。
    pub async fn access_token(&self) -> Option<String> {
        let g = self.device.inner.read().await;
        g.connect_token.clone().filter(|t| !t.trim().is_empty())
    }

    /// Refresh Core HTTP (media/presence/capabilities) with the IM bearer.
    /// A host-owned BFF bearer has a separate purpose and must remain untouched.
    pub async fn sync_core_http_context(&self, app_id: Option<&str>) -> Result<()> {
        let g = self.device.inner.read().await;
        self.install_http_token(&g, app_id, g.connect_token.as_deref())
            .await
    }

    async fn install_http_token(
        &self,
        g: &super::IMClientInner,
        app_id: Option<&str>,
        token: Option<&str>,
    ) -> Result<()> {
        if !self.inner_session_active(g)
            || !matches!(
                self.state(),
                SdkState::Connected | SdkState::Ready | SdkState::Reconnecting
            )
        {
            return Err(Self::not_connected());
        }
        let user_id = g
            .current_user_id
            .clone()
            .filter(|u| !u.is_empty())
            .ok_or_else(Self::not_connected)?;
        let token = token
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(Self::not_connected)?;
        let app = app_id
            .map(str::to_string)
            .unwrap_or_else(|| Self::resolve_app_id(g));
        let app = crate::domain::config::model::defaults::normalize_app_id(app);
        let http = g.http_request_context.clone().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "http_request_context not configured",
            )
        })?;
        http.set_auth_context(token.to_owned(), None).await;
        http.ensure_identity(&user_id, &app).await;
        Ok(())
    }

    /// 安装宿主托管令牌的续期回调：重连被网关按鉴权拒绝时，核心向宿主要一枚新的连接令牌。
    ///
    /// SDK 托管形态（配了 `auth`）不需要它，核心自己会向 Core API 换。
    /// 登录时重建会话也会保留它；传 `None` 卸下。
    pub async fn set_connect_token_refresher(
        &self,
        refresher: Option<Arc<dyn crate::domain::ConnectTokenRefresher>>,
    ) {
        let http = {
            let mut g = self.device.inner.write().await;
            g.connect_token_refresher = refresher.clone();
            g.http_request_context.clone()
        };
        if let Some(http) = http {
            let renewal = refresher.map(|r| {
                Arc::new(crate::runtime::session::credentials::ConnectTokenRenewal(r))
                    as Arc<dyn crate::infrastructure::transport::http::CoreBearerRenewal>
            });
            http.set_core_bearer_renewal(renewal).await;
        }
    }

    /// 安装宿主的图片转码（Web 页面用浏览器的编解码），在登录前装：之后每次登录建的发送都用它，
    /// 正在进行的会话沿用它建立时的。传 `None` 卸下（原生回到内置的，Web 不再出变体）。
    pub async fn set_media_transcoder(
        &self,
        transcoder: Option<Arc<dyn crate::domain::media::port::MediaTranscoder>>,
    ) {
        self.device.inner.write().await.media_transcoder = transcoder;
    }

    /// 更新 access token 并同步到共享 HTTP 上下文（token 刷新后调用）。
    pub async fn update_access_token(
        &self,
        access_token: impl Into<String>,
        app_id: Option<&str>,
    ) -> Result<()> {
        let token = access_token.into();
        if token.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "access_token must not be empty",
            ));
        }
        let generation = {
            let mut g = self.device.inner.write().await;
            self.install_http_token(&g, app_id, Some(&token)).await?;
            g.connect_token = Some(token);
            g.session_generation
        };
        self.attach_push_session(generation).await;
        Ok(())
    }

    /// An external refresh producer may update only the exact Core session and
    /// token it previously bound. No token family is inferred from JWT contents.
    pub async fn update_access_token_for_session(
        &self,
        token: String,
        expected_user: &str,
        expected_app: &str,
        expected_generation: u64,
        expected_token_fingerprint: [u8; 32],
    ) -> Result<()> {
        use sha2::Digest as _;
        if token.trim().is_empty() {
            return Err(Self::not_connected());
        }
        {
            let mut inner = self.device.inner.write().await;
            let current = inner
                .connect_token
                .as_deref()
                .ok_or_else(Self::not_connected)?;
            let fingerprint: [u8; 32] = sha2::Sha256::digest(current.as_bytes()).into();
            if inner.session_generation != expected_generation
                || inner.current_user_id.as_deref() != Some(expected_user)
                || Self::resolve_app_id(&inner)
                    != crate::domain::config::model::defaults::normalize_app_id(expected_app)
                // CONNECT may have installed this same token before the host push arrived.
                || (fingerprint != expected_token_fingerprint && current != token)
            {
                return Err(Self::not_connected());
            }
            let context = inner
                .http_request_context
                .clone()
                .ok_or_else(Self::not_connected)?;
            inner.connect_token = Some(token.clone());
            // Keep the generation lock through the local context writes. A late
            // refresh cannot write behind the next session's clear/install.
            context.set_auth_context(token, None).await;
            context.ensure_identity(expected_user, expected_app).await;
        }
        self.attach_push_session(expected_generation).await;
        Ok(())
    }

    /// 经注册表派发扩展能力（等价于 `capability_registry()?.invoke(...).await`）。
    pub async fn invoke_capability(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        app_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.connected_apis_sync()?
            .capability_registry
            .invoke(capability_id, payload, conversation_id, app_id)
            .await
    }

    /// 获取 SDK 事件总线（用于原始事件订阅或桥接到宿主事件系统）。
    pub(crate) async fn session_events(&self) -> Result<SessionEvents> {
        self.with_engine_async(|e| e.bus().clone().into_session_events())
            .await
    }

    pub async fn notification_handlers(&self) -> Result<Arc<NotificationHandlerRegistry>> {
        let g = self.read_inner_async().await?;
        g.notification_registry.clone().ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::InternalError, "ClientRuntime not built")
        })
    }

    /// 同步获取事件总线：仅用于非 async 上下文；热路径请用 [`Self::session_events`].
    pub(crate) fn session_events_sync(&self) -> Result<SessionEvents> {
        self.with_engine(|e| e.bus().clone().into_session_events())
    }
}
