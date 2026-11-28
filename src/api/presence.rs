use super::IMClient;
use crate::error::Result;
use std::sync::Arc;

pub use crate::runtime::presence::handle::{
    ConnectionQualityDto, DevicePresenceDto, PresenceApi, UserPresenceDto,
};

impl IMClient {
    /// 获取用户在线状态 API。
    pub fn presence(&self) -> Result<Arc<PresenceApi>> {
        Ok(self.runtime.connected_apis_sync()?.presence_api.clone())
    }

    pub async fn get_user_presence(&self, user_id: &str) -> Result<UserPresenceDto> {
        self.runtime
            .read_assembled_apis()
            .await?
            .presence_api
            .get_user_presence(user_id)
            .await
    }

    pub async fn batch_get_user_presence(
        &self,
        user_ids: &[String],
    ) -> Result<crate::application::queries::presence::BatchGetUserPresenceResponse> {
        self.runtime
            .read_assembled_apis()
            .await?
            .presence_api
            .batch_get_user_presence(user_ids)
            .await
    }

    pub async fn subscribe_user_presence(&self, user_ids: Vec<String>) -> Result<()> {
        self.runtime
            .read_assembled_apis()
            .await?
            .presence_api
            .subscribe_user_presence(user_ids)
            .await
    }
}
