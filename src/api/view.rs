use super::IMClient;
use crate::domain::{
    CloseViewRequest, CloseViewResponse, LoadNewerTimelineViewRequest,
    LoadOlderTimelineViewRequest, OpenConversationListViewRequest, OpenTimelineViewRequest,
    PrefetchGalleryRequest, TimelineViewPageResponse, TimelineViewRequest, ViewOpenResponse,
};
use crate::error::Result;
use std::sync::Arc;

pub use crate::runtime::timeline::view::handle::ViewApi;

impl ViewApi {
    /// 打开时间线视图。不带 `anchor` 时是最新窗口；带 `anchor` 时围绕目标消息打开
    /// （目标之前、之后各取半页），快照的 `anchorKey` 是目标行的行键。
    pub async fn open_timeline(
        &self,
        request: OpenTimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.engine.open_timeline(request).await
    }

    /// 往旧翻一页。窗口最旧一行为 `O`、页大小 `L`：
    ///
    /// 1. `O-1` 落在某段区间 `[r, ..]` 里：读本地 seq 在 `[r, O-1]` 内、由新到旧的 `L` 行；
    ///    不够 `L` 行而 `r = 1` 就是到了起点；`r > 1` 则以 `before = r` 回填缺的行数，区间扩展后
    ///    在新的区间内接着读。
    /// 2. 区间之外先读取能直接接上窗口的本地连续行，再从第一个缺失位置请求回填。
    /// 3. 断网时返回已经读取的连续行。如果一条也接不上，显示缺口下面独立的一段本地历史；
    ///    将窗口标为脱离最新，让向新翻页仍能补齐缺口。其他回填错误保留已有行，并交给宿主。
    /// 4. 窗口里没有已发送的行：以会话已知最新 seq 之上一位为 `O`。
    ///
    /// 并入的行只经 `view.updated` 推出；返回值只有并入了几行与包含这一页的版本号。
    /// 往旧翻超过窗口上限时从新的一端裁掉，窗口随之脱离最新。
    pub async fn load_older_timeline(
        &self,
        request: LoadOlderTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.engine.load_older_timeline(request).await
    }

    /// 往新翻一页，与 [`Self::load_older_timeline`] 对称：在覆盖 `N+1` 的区间内读本地更新的行，
    /// 碰到区间边界就取一页向新的同步页（不推进同步游标）；窗口新的一端接上最高已证实 seq 时
    /// 接在最新，此后实时消息追加进来。取页失败时先并入已经读到的连续行，再返回错误。
    /// 已经接在最新时什么也不做。往新翻超过窗口上限时从旧的一端裁掉。
    pub async fn load_newer_timeline(
        &self,
        request: LoadNewerTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.engine.load_newer_timeline(request).await
    }

    /// 窗口直接换成最新窗口（与不带锚点的打开相同），版本号递增并以快照推出。
    pub async fn jump_to_latest_timeline(
        &self,
        request: TimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.engine.jump_to_latest_timeline(request).await
    }

    /// 视图当前的快照与版本号（宿主发现版本号不连续时整体替换用）。
    pub async fn timeline_snapshot(
        &self,
        request: TimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.engine.timeline_snapshot(request).await
    }

    /// 画廊打开或翻到 `messageId` 这张：核心先取它的原图，再取视图里前后各两张图片消息的原图进缓存，
    /// 取到的行带着 `localPath` 随视图修订推出。
    pub async fn prefetch_gallery(&self, request: PrefetchGalleryRequest) -> Result<()> {
        self.engine.prefetch_gallery(request).await
    }

    pub async fn open_conversation_list(
        &self,
        request: OpenConversationListViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.engine.open_conversation_list(request).await
    }

    pub async fn close(&self, request: CloseViewRequest) -> Result<CloseViewResponse> {
        self.engine.close(request).await
    }
}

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
