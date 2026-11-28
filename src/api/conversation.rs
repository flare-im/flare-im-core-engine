use super::IMClient;
use crate::error::Result;

pub use crate::runtime::session::conversation::ConversationApi;

impl IMClient {
    /// 获取会话 API 门面；未连接时返回 `NotConnected`。
    pub fn conversation(&self) -> Result<ConversationApi> {
        Ok(self.runtime.connected_apis_sync()?.conversation_api.clone())
    }

    pub async fn conversation_async(&self) -> Result<ConversationApi> {
        Ok(self
            .runtime
            .read_assembled_apis()
            .await?
            .conversation_api
            .clone())
    }
}
