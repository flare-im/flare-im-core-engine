//! 在线状态入口：查询用户与设备的在线状态、踢设备、订阅变化。实现在 `runtime::presence`。

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::RwLock;

pub use crate::application::queries::presence::{
    ConnectionQualityDto, DevicePresenceDto, UserPresenceDto,
};
use crate::error::Result;
use crate::events::EventBus;
use crate::infrastructure::transport::http::HttpClient;
use crate::runtime::presence::PresenceEngine;

#[derive(Clone)]
pub struct PresenceApi {
    engine: PresenceEngine,
}

impl PresenceApi {
    pub(crate) fn for_session(self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        Self {
            engine: self.engine.for_session(watch),
        }
    }

    pub(crate) fn push_http(&self) -> HttpClient {
        self.engine.push_http()
    }

    pub(crate) fn push_device_id(&self) -> String {
        self.engine.push_device_id()
    }

    /// `http` is the Core API client (IM bearer, the deployment's TLS trust).
    pub fn new(
        http: HttpClient,
        current_user_id: Arc<RwLock<String>>,
        device_id: impl Into<String>,
        _default_tenant_id: impl Into<String>,
        bus: EventBus,
    ) -> Self {
        Self {
            engine: PresenceEngine::new(http, current_user_id, device_id, bus),
        }
    }

    pub async fn get_user_presence(&self, user_id: &str) -> Result<UserPresenceDto> {
        self.engine.get_user_presence(user_id).await
    }

    pub async fn batch_get_user_presence(
        &self,
        user_ids: &[String],
    ) -> Result<crate::application::queries::presence::BatchGetUserPresenceResponse> {
        self.engine.batch_get_user_presence(user_ids).await
    }

    pub async fn list_current_user_devices(&self) -> Result<Vec<DevicePresenceDto>> {
        self.engine.list_current_user_devices().await
    }

    pub async fn get_device(&self, device_id: &str) -> Result<DevicePresenceDto> {
        self.engine.get_device(device_id).await
    }

    pub async fn kick_device(&self, device_id: &str, reason: &str) -> Result<bool> {
        self.engine.kick_device(device_id, reason).await
    }

    pub async fn logout_current_device_presence(&self) -> Result<()> {
        self.engine.logout_current_device_presence().await
    }

    pub(crate) async fn logout_user_device_presence(&self, user_id: &str) -> Result<()> {
        self.engine.logout_user_device_presence(user_id).await
    }

    /// Adds up to 100 distinct users to the session's presence subscription.
    /// Snapshots arrive asynchronously on the presence change event stream.
    pub async fn subscribe_user_presence(&self, user_ids: Vec<String>) -> Result<()> {
        self.engine.subscribe_user_presence(user_ids).await
    }
}
