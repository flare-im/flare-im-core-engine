use super::IMClient;
use crate::error::Result;
use std::sync::Arc;

pub use crate::runtime::timeline::view::handle::ViewApi;

impl IMClient {
    /// 获取 core observable view API；未连接时返回 `NotConnected`。
    pub fn view(&self) -> Result<Arc<ViewApi>> {
        Ok(self.connected_apis_sync()?.view_api.clone())
    }

    pub async fn view_async(&self) -> Result<Arc<ViewApi>> {
        Ok(self.read_assembled_apis().await?.view_api.clone())
    }
}
