//! 在线状态：网关 REST 读写，加上按事件更新、按会话用户隔离的缓存。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock};

use crate::application::queries::presence::{
    BatchGetUserPresenceResponse, ConnectionQualityDto, DevicePresenceDto, UserPresenceDto,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{EventBus, MessageEvent, SdkEvent};
use crate::infrastructure::transport::http::{HttpApiResponse, HttpClient, unwrap_api_response};
use crate::runtime::session::guard::SessionGuard;
use wire::BatchGetUserPresenceHttpRequest;

mod wire;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchGetUserPresenceHttpResponse {
    presences: HashMap<String, UserPresenceDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LogoutPresenceHttpRequest {
    conversation_id: String,
}

/// `POST /api/v1/presence/logout` 的 `data`：网关回 `{"success": bool}`（Online 登出的结果），
/// 不是空体。按 `()` 解码会在每次登出时报「error decoding response body」。
#[derive(Debug, Deserialize)]
struct LogoutPresenceHttpResponse {
    success: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListUserDevicesHttpResponse {
    devices: Vec<DevicePresenceDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct KickDeviceHttpRequest {
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KickDeviceHttpResponse {
    success: bool,
}

#[derive(Clone)]
pub(crate) struct PresenceEngine {
    session_guard: SessionGuard,
    http: HttpClient,
    current_user_id: Arc<RwLock<String>>,
    device_id: String,
    cache: Arc<RwLock<HashMap<String, UserPresenceDto>>>,
    cache_owner_user_id: Arc<RwLock<Option<String>>>,
    subscribed_user_ids: Arc<Mutex<HashSet<String>>>,
}

impl PresenceEngine {
    pub(crate) fn for_session(mut self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        self.session_guard.bind(watch);
        self
    }

    pub(crate) fn push_http(&self) -> HttpClient {
        self.http.clone()
    }
    pub(crate) fn push_device_id(&self) -> String {
        self.device_id.clone()
    }
    /// `http` is the Core API client (IM bearer, the deployment's TLS trust).
    pub(crate) fn new(
        http: HttpClient,
        current_user_id: Arc<RwLock<String>>,
        device_id: impl Into<String>,
        default_tenant_id: impl Into<String>,
        bus: EventBus,
    ) -> Self {
        let http = http.with_core_bearer();
        let cache = Arc::new(RwLock::new(HashMap::new()));
        let cache_owner_user_id = Arc::new(RwLock::new(None));
        let cache_for_task = cache.clone();
        let cache_owner_for_task = cache_owner_user_id.clone();
        let current_user_id_for_task = current_user_id.clone();
        let mut rx = bus.subscribe();
        crate::runtime::executor::spawn_background(async move {
            loop {
                let ev = match rx.recv().await {
                    Ok(event) => event,
                    Err(_) => break,
                };
                if let SdkEvent::Message(MessageEvent::PresenceChanged {
                    conversation_id,
                    event,
                }) = ev
                {
                    let owner_user_id = current_user_id_for_task.read().await.trim().to_string();
                    if owner_user_id.is_empty() {
                        continue;
                    }
                    {
                        let mut owner = cache_owner_for_task.write().await;
                        if owner.as_deref() != Some(owner_user_id.as_str()) {
                            cache_for_task.write().await.clear();
                            *owner = Some(owner_user_id);
                        }
                    }
                    let user_id = event.user_id.clone();
                    let status = event.status.clone();
                    let is_online = !status.eq_ignore_ascii_case("offline")
                        && !status.eq_ignore_ascii_case("invisible");
                    let dto = UserPresenceDto {
                        user_id: user_id.clone(),
                        is_online,
                        status,
                        last_seen_ms: chrono::Utc::now().timestamp_millis(),
                        devices: vec![DevicePresenceDto {
                            device_id: String::new(),
                            platform: String::new(),
                            model: String::new(),
                            os_version: String::new(),
                            last_active_time_ms: chrono::Utc::now().timestamp_millis(),
                            priority: 0,
                            token_version: 0,
                            connection_quality: None,
                            conversation_id,
                            gateway_id: String::new(),
                            server_id: String::new(),
                        }],
                        display: None,
                    };
                    cache_for_task.write().await.insert(user_id, dto);
                }
            }
        });

        let _ =
            crate::domain::config::model::defaults::normalize_tenant_id(default_tenant_id.into());
        Self {
            session_guard: SessionGuard::new(current_user_id.clone(), "presence"),
            http,
            current_user_id,
            device_id: device_id.into().trim().to_string(),
            cache,
            cache_owner_user_id,
            subscribed_user_ids: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    fn offline(user_id: &str) -> UserPresenceDto {
        UserPresenceDto {
            user_id: user_id.to_string(),
            is_online: false,
            status: "offline".to_string(),
            last_seen_ms: 0,
            devices: Vec::new(),
            display: None,
        }
    }

    async fn ensure_session_cache(&self) -> Result<String> {
        let user_id = self
            .session_guard
            .capture_user()
            .await?
            .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
        let should_clear = {
            let mut owner = self.cache_owner_user_id.write().await;
            if owner.as_deref() == Some(user_id.as_str()) {
                false
            } else {
                *owner = Some(user_id.clone());
                true
            }
        };
        if should_clear {
            self.cache.write().await.clear();
        }
        Ok(user_id)
    }

    async fn fetch_user_presence_unbound(&self, user_id: &str) -> Result<UserPresenceDto> {
        let path = format!("/api/v1/presence/users/{user_id}");
        let body: HttpApiResponse<UserPresenceDto> = self.http.get(&path, None).await?;
        unwrap_api_response(body, "get user presence")
    }

    async fn fetch_user_presence(&self, user_id: &str) -> Result<UserPresenceDto> {
        let api = self.clone();
        let user_id = user_id.to_string();
        self.session_guard
            .run_with_user(move |session_user_id| async move {
                let session_user_id = session_user_id
                    .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
                let dto = api.fetch_user_presence_unbound(&user_id).await?;
                api.session_guard
                    .ensure_unchanged(Some(&session_user_id))
                    .await?;
                api.cache.write().await.insert(user_id, dto.clone());
                Ok(dto)
            })
            .await
    }

    pub(crate) async fn get_user_presence(&self, user_id: &str) -> Result<UserPresenceDto> {
        let uid = user_id.trim();
        if uid.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.presence.user_id_required",
            ));
        }
        self.ensure_session_cache().await?;
        if let Some(cached) = self.cache.read().await.get(uid).cloned() {
            return Ok(cached.projected());
        }
        match self.fetch_user_presence(uid).await {
            Ok(dto) => Ok(dto.projected()),
            Err(err) if err.code() == Some(ErrorCode::NotConnected) => Err(err),
            Err(_) => Ok(Self::offline(uid).projected()),
        }
    }

    pub(crate) async fn batch_get_user_presence(
        &self,
        user_ids: &[String],
    ) -> Result<BatchGetUserPresenceResponse> {
        let ids: Vec<String> = user_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if ids.is_empty() {
            return Ok(BatchGetUserPresenceResponse::default());
        }
        self.ensure_session_cache().await?;

        let mut out = HashMap::new();
        let mut missing = Vec::new();
        {
            let cache = self.cache.read().await;
            for id in &ids {
                if let Some(dto) = cache.get(id) {
                    out.insert(id.clone(), dto.clone());
                } else {
                    missing.push(id.clone());
                }
            }
        }

        if !missing.is_empty() {
            let req = BatchGetUserPresenceHttpRequest {
                user_ids: missing.clone(),
            };
            let api = self.clone();
            let fetch_result = self
                .session_guard
                .run_with_user(move |session_user_id| async move {
                    let session_user_id = session_user_id.ok_or_else(|| {
                        CoreSdkError::localized(ErrorCode::NotConnected, "未连接")
                    })?;
                    let body = api
                        .http
                        .post::<_, HttpApiResponse<BatchGetUserPresenceHttpResponse>>(
                            "/api/v1/presence/users/batch",
                            &req,
                        )
                        .await?;
                    let data = unwrap_api_response(body, "batch get user presence")?;
                    api.session_guard
                        .ensure_unchanged(Some(&session_user_id))
                        .await?;
                    Ok(data)
                })
                .await;
            match fetch_result {
                Ok(body) => {
                    let mut cache = self.cache.write().await;
                    for (user_id, dto) in body.presences {
                        cache.insert(user_id.clone(), dto.clone());
                        out.insert(user_id, dto);
                    }
                }
                Err(err) if err.code() == Some(ErrorCode::NotConnected) => return Err(err),
                Err(_) => {
                    for id in missing {
                        out.entry(id.clone()).or_insert_with(|| Self::offline(&id));
                    }
                }
            }
        }

        // One entry per distinct requested id, in request order.
        let mut presences = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(mut dto) = out.remove(&id) {
                if dto.user_id.is_empty() {
                    dto.user_id = id;
                }
                presences.push(dto.projected());
            } else if !presences.iter().any(|p: &UserPresenceDto| p.user_id == id) {
                presences.push(Self::offline(&id).projected());
            }
        }
        Ok(BatchGetUserPresenceResponse { presences })
    }

    pub(crate) async fn list_current_user_devices(&self) -> Result<Vec<DevicePresenceDto>> {
        let api = self.clone();
        self.session_guard
            .run_with_user(move |session_user_id| async move {
                let user_id = session_user_id
                    .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
                let path = format!("/api/v1/presence/users/{user_id}/devices");
                let body: HttpApiResponse<ListUserDevicesHttpResponse> =
                    api.http.get(&path, None).await?;
                let data = unwrap_api_response(body, "list user devices")?;
                Ok(data.devices)
            })
            .await
    }

    pub(crate) async fn get_device(&self, device_id: &str) -> Result<DevicePresenceDto> {
        let device_id = device_id.trim();
        if device_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.presence.device_id_required",
            ));
        }
        let path = format!("/api/v1/presence/devices/{device_id}");
        let body: HttpApiResponse<DevicePresenceDto> = self.http.get(&path, None).await?;
        unwrap_api_response(body, "get device")
    }

    pub(crate) async fn kick_device(&self, device_id: &str, reason: &str) -> Result<bool> {
        let device_id = device_id.trim();
        if device_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.presence.device_id_required",
            ));
        }
        let req = KickDeviceHttpRequest {
            reason: reason.trim().to_string(),
        };
        let path = format!("/api/v1/presence/devices/{device_id}/kick");
        let body: HttpApiResponse<KickDeviceHttpResponse> = self.http.post(&path, &req).await?;
        Ok(unwrap_api_response(body, "kick device")?.success)
    }

    pub(crate) async fn logout_current_device_presence(&self) -> Result<()> {
        let user_id = self.current_user_id.read().await.trim().to_string();
        if user_id.is_empty() {
            return Ok(());
        }
        self.logout_user_device_presence(&user_id).await
    }

    pub(crate) async fn logout_user_device_presence(&self, user_id: &str) -> Result<()> {
        let user_id = user_id.trim().to_string();
        if user_id.is_empty() {
            return Ok(());
        }

        let device_id = self.device_id.trim();
        if device_id.is_empty() {
            return Ok(());
        }

        let presence = self.fetch_user_presence_unbound(&user_id).await?;
        let Some(device) = current_device_presence(presence.devices, device_id) else {
            self.cache.write().await.clear();
            return Ok(());
        };

        let req = LogoutPresenceHttpRequest {
            conversation_id: device.conversation_id,
        };
        let body: HttpApiResponse<LogoutPresenceHttpResponse> =
            self.http.post("/api/v1/presence/logout", &req).await?;
        let logout = unwrap_api_response(body, "logout presence")?;
        if !logout.success {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "logout presence failed: the online service did not end the session",
            ));
        }
        self.cache.write().await.clear();
        Ok(())
    }

    pub(crate) async fn subscribe_user_presence(&self, user_ids: Vec<String>) -> Result<()> {
        self.ensure_session_cache().await?;
        let mut subscribed = self.subscribed_user_ids.lock().await;
        for user_id in user_ids {
            let uid = user_id.trim();
            if !uid.is_empty() {
                subscribed.insert(uid.to_string());
            }
        }
        Ok(())
    }
}

fn current_device_presence(
    devices: Vec<DevicePresenceDto>,
    device_id: &str,
) -> Option<DevicePresenceDto> {
    let device_id = device_id.trim();
    if device_id.is_empty() {
        return None;
    }
    devices.into_iter().find(|device| {
        device.device_id.trim() == device_id && !device.conversation_id.trim().is_empty()
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/presence/mod/tests.rs"]
mod tests;

pub(crate) mod handle;
