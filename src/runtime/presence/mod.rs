//! 在线状态：网关 REST 读写，加上按事件更新、按会话用户隔离的缓存。

use std::collections::HashSet;
use std::sync::Arc;

use tokio::sync::{RwLock, mpsc, watch};

use crate::application::queries::presence::{
    BatchGetUserPresenceResponse, ConnectionQualityDto, DevicePresenceDto, UserPresenceDto,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{
    EventBus, MessageEvent, MessageEventType, PresenceChangeOrigin, SdkEvent, SdkEventType,
};
use crate::infrastructure::protocol::wire::presence::{
    HttpConnectionQuality, HttpDevicePresence, HttpUserPresence, KickDeviceHttpRequest,
    KickDeviceHttpResponse, ListUserDevicesHttpResponse, LogoutPresenceHttpRequest,
    LogoutPresenceHttpResponse,
};
use crate::infrastructure::transport::http::{
    HttpApiResponse, HttpClient, encode_path_segment, unwrap_api_response,
};
use crate::runtime::session::guard::SessionGuard;
use cache::PresenceCache;

mod cache;
mod refresh;
mod subscriptions;

#[derive(Clone)]
pub(crate) struct PresenceEngine {
    session_guard: SessionGuard,
    http: HttpClient,
    current_user_id: Arc<RwLock<String>>,
    device_id: String,
    cache: Arc<RwLock<PresenceCache>>,
    refreshes: mpsc::Sender<refresh::RefreshBatch>,
    subscriptions: watch::Sender<Option<subscriptions::Registration>>,
}

impl From<HttpUserPresence> for UserPresenceDto {
    fn from(value: HttpUserPresence) -> Self {
        Self {
            user_id: value.user_id,
            is_online: value.is_online,
            status: if value.is_online { "online" } else { "offline" }.into(),
            last_seen_ms: value.last_seen.map_or(0, |time| time.timestamp_millis()),
            devices: value.devices.into_iter().map(Into::into).collect(),
            display: None,
            freshness: Default::default(),
        }
    }
}

impl From<HttpDevicePresence> for DevicePresenceDto {
    fn from(value: HttpDevicePresence) -> Self {
        Self {
            device_id: value.device_id,
            platform: value.platform,
            model: value.model,
            os_version: value.os_version,
            last_active_time_ms: value
                .last_active_time
                .map_or(0, |time| time.timestamp_millis()),
            priority: flare_im_core_protocol_grpc_types::common::DevicePriority::from_str_name(
                &value.priority,
            )
            .map_or(0, |priority| priority as i32),
            token_version: value.token_version.parse().unwrap_or_default(),
            connection_quality: value.connection_quality.map(Into::into),
            conversation_id: value.conversation_id,
            gateway_id: value.gateway_id,
            server_id: value.server_id,
        }
    }
}

impl From<HttpConnectionQuality> for ConnectionQualityDto {
    fn from(value: HttpConnectionQuality) -> Self {
        Self {
            rtt_ms: value.rtt_ms,
            packet_loss_rate: value.packet_loss_rate,
            last_measured_at: value.last_measured_at,
            network_type: value.network_type,
            signal_strength: value.signal_strength,
        }
    }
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
        bus: EventBus,
    ) -> Self {
        let http = http.with_core_bearer();
        let cache = Arc::new(RwLock::new(PresenceCache::default()));
        let cache_for_task = cache.clone();
        let current_user_id_for_task = current_user_id.clone();
        let refreshes = refresh::start(http.clone(), cache.clone(), bus.clone());
        let subscriptions = subscriptions::start(http.clone(), cache.clone(), bus.clone());
        let mut rx = bus.subscribe_filter(SdkEventType::Message(MessageEventType::PresenceChanged));
        crate::runtime::executor::spawn_background(async move {
            loop {
                let ev = match rx.recv().await {
                    Ok(event) => event,
                    Err(_) => break,
                };
                if let SdkEvent::Sync(crate::events::SyncNotify::ResyncNeeded { .. }) = ev {
                    cache_for_task.write().await.clear();
                } else if let SdkEvent::Message(MessageEvent::PresenceChanged {
                    conversation_id,
                    event,
                    origin: PresenceChangeOrigin::Realtime,
                }) = ev
                {
                    let user = current_user_id_for_task.read().await;
                    let owner_user_id = user.trim();
                    if owner_user_id.is_empty() {
                        continue;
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
                        freshness: Default::default(),
                    };
                    let mut cache = cache_for_task.write().await;
                    cache.select_owner(owner_user_id);
                    cache.apply_hint(owner_user_id, user_id, dto);
                }
            }
        });

        Self {
            session_guard: SessionGuard::new(current_user_id.clone(), "presence"),
            http,
            current_user_id,
            device_id: device_id.into().trim().to_string(),
            cache,
            refreshes,
            subscriptions,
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
            freshness: Default::default(),
        }
    }

    async fn ensure_session_cache(&self) -> Result<String> {
        let user_id = self
            .session_guard
            .capture_user()
            .await?
            .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
        let user = self.current_user_id.read().await;
        if user.trim() != user_id || self.session_guard.retired() {
            return Err(self.session_guard.session_changed_error());
        }
        self.cache.write().await.select_owner(&user_id);
        Ok(user_id)
    }

    async fn fetch_user_presence_from_gateway(
        &self,
        user_segment: &str,
    ) -> Result<UserPresenceDto> {
        let path = format!("/api/v1/presence/users/{user_segment}");
        let body: HttpApiResponse<HttpUserPresence> = self.http.get(&path, None).await?;
        unwrap_api_response(body, "get user presence").map(Into::into)
    }

    pub(crate) async fn get_user_presence(&self, user_id: &str) -> Result<UserPresenceDto> {
        let id = user_id.trim();
        presence_path_segment(id, "sdk.presence.user_id_required")?;
        let owner = self.ensure_session_cache().await?;
        let presence = self.read_projection(&owner, &[id]).await?;
        Ok(presence
            .into_iter()
            .next()
            .unwrap_or_else(|| Self::offline(id).projected()))
    }

    pub(crate) async fn batch_get_user_presence(
        &self,
        user_ids: &[String],
    ) -> Result<BatchGetUserPresenceResponse> {
        let mut seen = HashSet::new();
        let ids: Vec<&str> = user_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty() && seen.insert(*id))
            .collect();
        if ids.is_empty() {
            return Ok(BatchGetUserPresenceResponse::default());
        }
        let owner = self.ensure_session_cache().await?;
        let presences = self.read_projection(&owner, &ids).await?;
        Ok(BatchGetUserPresenceResponse { presences })
    }

    async fn read_projection(&self, owner: &str, ids: &[&str]) -> Result<Vec<UserPresenceDto>> {
        let now = chrono::Utc::now().timestamp_millis();
        let mut cache = self.cache.write().await;
        let presences = ids
            .iter()
            .map(|id| {
                cache
                    .get(owner, id)
                    .cloned()
                    .unwrap_or_else(|| Self::offline(id))
                    .projected()
            })
            .collect();
        for chunk in ids.chunks(refresh::REFRESH_BATCH_SIZE) {
            let Ok(slot) = self.refreshes.try_reserve() else {
                break;
            };
            let peers: Vec<_> = chunk
                .iter()
                .filter_map(|id| cache.reserve_refresh(owner, id, now))
                .collect();
            if !peers.is_empty() {
                slot.send(refresh::RefreshBatch {
                    guard: self.session_guard.clone(),
                    owner: owner.to_owned(),
                    peers,
                });
            }
        }
        drop(cache);
        self.session_guard.ensure_unchanged(Some(owner)).await?;
        Ok(presences)
    }

    pub(crate) async fn list_current_user_devices(&self) -> Result<Vec<DevicePresenceDto>> {
        self.session_guard
            .run_with_user(move |session_user_id| async move {
                let user_id = session_user_id
                    .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
                let segment = presence_path_segment(&user_id, "sdk.presence.user_id_required")?;
                let path = format!("/api/v1/presence/users/{segment}/devices");
                let body: HttpApiResponse<ListUserDevicesHttpResponse<HttpDevicePresence>> =
                    self.http.get(&path, None).await?;
                let data = unwrap_api_response(body, "list user devices")?;
                Ok(data.devices.into_iter().map(Into::into).collect())
            })
            .await
    }

    pub(crate) async fn get_device(&self, device_id: &str) -> Result<DevicePresenceDto> {
        let segment = presence_path_segment(device_id.trim(), "sdk.presence.device_id_required")?;
        self.session_guard
            .run(async {
                let path = format!("/api/v1/presence/devices/{segment}");
                let body: HttpApiResponse<HttpDevicePresence> = self.http.get(&path, None).await?;
                unwrap_api_response(body, "get device").map(Into::into)
            })
            .await
    }

    pub(crate) async fn kick_device(&self, device_id: &str, reason: &str) -> Result<bool> {
        let segment = presence_path_segment(device_id.trim(), "sdk.presence.device_id_required")?;
        self.session_guard
            .run(async {
                let req = KickDeviceHttpRequest {
                    reason: reason.trim().to_string(),
                };
                let path = format!("/api/v1/presence/devices/{segment}/kick");
                let body: HttpApiResponse<KickDeviceHttpResponse> =
                    self.http.post(&path, &req).await?;
                Ok(unwrap_api_response(body, "kick device")?.success)
            })
            .await
    }

    pub(crate) async fn logout_current_device_presence(&self) -> Result<()> {
        self.session_guard
            .run_with_user(|user_id| async move {
                let user_id = user_id
                    .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))?;
                self.logout_user_device_presence(&user_id).await
            })
            .await
    }

    pub(crate) async fn logout_user_device_presence(&self, user_id: &str) -> Result<()> {
        let device_id = self.device_id.trim();
        if device_id.is_empty() {
            return Ok(());
        }

        let segment = presence_path_segment(user_id.trim(), "sdk.presence.user_id_required")?;
        let presence = self.fetch_user_presence_from_gateway(&segment).await?;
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
        let owner = self.ensure_session_cache().await?;
        subscriptions::register(
            &self.subscriptions,
            owner,
            self.session_guard.clone(),
            user_ids,
        )
    }
}

fn presence_path_segment<'a>(
    value: &'a str,
    required_message: &'static str,
) -> Result<std::borrow::Cow<'a, str>> {
    encode_path_segment(value).ok_or_else(|| {
        let message = if value.is_empty() {
            required_message
        } else {
            "invalid presence path identifier"
        };
        CoreSdkError::localized(ErrorCode::InvalidParameter, message)
    })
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
