use super::IMClient;
use crate::error::Result;
use std::sync::Arc;

pub use crate::runtime::session::message::{EditRichDocRequest, MessageApi};
pub use crate::runtime::session::message_build::{
    CreateLocationRequest, CreateRichDocRequest, CreateStickerRequest, MessageBuildApi,
};

impl IMClient {
    /// 获取消息 API 门面；未连接时返回 `NotConnected`。
    pub fn message(&self) -> Result<MessageApi> {
        Ok(self.connected_apis_sync()?.message_api.clone())
    }

    /// 获取消息构建 API（负责组装 `IMMessage`）；未连接时返回 `NotConnected`。
    pub fn message_build(&self) -> Result<Arc<MessageBuildApi>> {
        Ok(self.connected_apis_sync()?.message_build_api.clone())
    }

    pub async fn message_async(&self) -> Result<MessageApi> {
        Ok(self.read_assembled_apis().await?.message_api.clone())
    }
}
