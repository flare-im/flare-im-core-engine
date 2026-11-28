use super::IMClient;
use crate::error::Result;
use std::sync::Arc;

pub use crate::runtime::timeline::view::handle::ViewApi;

impl IMClient {
    /// 获取 core observable view API；未连接时返回 `NotConnected`。
    pub fn view(&self) -> Result<Arc<ViewApi>> {
        Ok(self.runtime.connected_apis_sync()?.view_api.clone())
    }

    pub async fn view_async(&self) -> Result<Arc<ViewApi>> {
        Ok(self.runtime.read_assembled_apis().await?.view_api.clone())
    }
}

impl IMClient {
    /// 打开会话时间线：升为前台，后续收敛优先补齐该会话（秒展示）。未连接时 no-op。
    /// 注意力仅为优先级 hint，非正确性关键——缺口修复保证最终完整。
    pub fn open_timeline(&self, conversation_id: &str) {
        self.runtime.open_timeline(conversation_id)
    }

    /// 关闭会话时间线：若为当前前台则清空。未连接时 no-op。
    pub fn close_timeline(&self, conversation_id: &str) {
        self.runtime.close_timeline(conversation_id)
    }

    /// 设置可见会话列表窗口（滑动时整窗替换）：这些会话在收敛中次于前台优先。未连接时 no-op。
    pub fn set_visible_conversations(&self, conversation_ids: &[String]) {
        self.runtime.set_visible_conversations(conversation_ids)
    }
}
