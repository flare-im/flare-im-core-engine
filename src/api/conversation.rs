use super::IMClient;
use crate::application::commands::conversation::operations::ConversationCommands;
use crate::application::queries::conversation::reads::ConversationQueries;
use crate::domain::conversation::model::ConversationType;
use crate::domain::timeline::model::ReadResult;
use crate::domain::{
    BootstrapHomeTimelineRequest, ConversationListQuery, ConversationTimelineSnapshot,
    ConversationView, HomeTimelineSnapshot, OpenConversationTimelineRequest,
};
use crate::error::Result;
use crate::runtime::session::AccountSnapshot;

#[derive(Clone)]
pub struct ConversationApi {
    commands: ConversationCommands,
    queries: ConversationQueries,
}

impl ConversationApi {
    pub(crate) fn from_snapshot(snapshot: &AccountSnapshot) -> Self {
        Self {
            commands: snapshot.conversation_commands.clone(),
            queries: snapshot.conversation_queries.clone(),
        }
    }

    pub async fn current_user_id(&self) -> Result<String> {
        self.commands.current_user_id().await
    }

    /// 获取或创建单个会话：有则返回，无则创建并落库后返回，保证 list() 能立即看到新会话。
    /// 新建时 `channel_id` 恒为入参 `source_id`（与类型无关）。
    pub async fn get_or_create(
        &self,
        source_id: &str,
        conversation_type: &ConversationType,
    ) -> Result<ConversationView> {
        self.commands
            .get_or_create(source_id, conversation_type)
            .await
    }

    /// 通过用户 ID 列表获取或创建群聊。本机会话会保存成员 ID，发送群消息时用于服务端补齐参与者。
    pub async fn get_or_create_group_by_user_ids(
        &self,
        user_ids: &[String],
        display_name: Option<&str>,
    ) -> Result<ConversationView> {
        self.commands
            .get_or_create_group_by_user_ids(user_ids, display_name)
            .await
    }

    pub async fn list(&self) -> Result<ReadResult<Vec<ConversationView>>> {
        self.queries.list().await
    }

    /// 按会话状态与类型筛选本地投影，附带账号同步检查点。
    pub async fn list_by_query(
        &self,
        query: ConversationListQuery,
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        self.queries.list_by_query(query).await
    }

    /// 含已归档会话的完整列表。
    pub async fn list_including_archived(&self) -> Result<ReadResult<Vec<ConversationView>>> {
        self.queries.list_including_archived().await
    }

    pub async fn get(&self, conversation_id: &str) -> Result<ReadResult<Option<ConversationView>>> {
        self.queries.get(conversation_id).await
    }

    /// 会话里的一名成员：服务端同步的参与者事实，名称按读取会话时的投影给出；
    /// 未装资料 provider 时名称为结构化的「无名」。不在会话中返回 None。
    pub async fn member(
        &self,
        member: crate::domain::MemberRef,
    ) -> Result<ReadResult<Option<crate::domain::ConversationParticipantView>>> {
        self.queries.member(member).await
    }

    /// 批量获取会话（按 id 列表，不存在的跳过）
    pub async fn get_multiple(
        &self,
        conversation_ids: &[String],
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        self.queries.get_multiple(conversation_ids).await
    }

    /// 分页会话列表（cursor 为会话 id 表示从此之后开始，limit 为条数）
    pub async fn list_paginated(
        &self,
        cursor: Option<&str>,
        limit: Option<u32>,
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        self.queries.list_paginated(cursor, limit).await
    }

    pub async fn list_raw(&self) -> Result<ReadResult<Vec<ConversationView>>> {
        self.queries.list_raw().await
    }

    /// 未读总数（Tab 角标）：全部会话按 [`crate::domain::total_unread`] 的口径求和——已归档不计，
    /// 免打扰只计「@我」。宿主的角标只读这个数，不再自己对会话列表求和。
    pub async fn total_unread(&self) -> Result<ReadResult<u64>> {
        self.queries.total_unread().await
    }

    /// 读取本地会话摘要、未读总数和同步检查点。
    ///
    /// `total_unread` 按全部会话计（[`crate::domain::total_unread`]），先求和再截断首屏，不随首屏条数变化。
    pub async fn bootstrap_home(
        &self,
        request: BootstrapHomeTimelineRequest,
    ) -> Result<HomeTimelineSnapshot> {
        self.queries.bootstrap_home(request).await
    }

    /// 读取本地会话摘要和最近消息窗口。
    ///
    /// 窗口由新到旧取：比最高已证实 seq 新的行（刚由实时推送写入的头部未证实行）与待发送行照收，
    /// 其余的行必须落在接着最新的那一段已证实区间里，碰到区间外的行就停，不把隔着缺口的旧行
    /// 接到窗口下面。`has_more`（视图的 hasOlder）只由区间与窗口之下的本地行决定，不再按
    /// 「本地页装满没有」或「最旧一条是不是 seq 1」去猜。
    pub async fn open_timeline(
        &self,
        request: OpenConversationTimelineRequest,
    ) -> Result<ConversationTimelineSnapshot> {
        self.queries.open_timeline(request).await
    }

    pub async fn mark_read(&self, conversation_id: &str, read_seq: u64) -> Result<()> {
        self.commands.mark_read(conversation_id, read_seq).await
    }

    pub async fn delete(&self, conversation_id: &str) -> Result<()> {
        self.commands.delete(conversation_id).await
    }

    pub async fn set_pinned(&self, conversation_id: &str, pinned: bool) -> Result<()> {
        self.commands.set_pinned(conversation_id, pinned).await
    }

    pub async fn set_muted(&self, conversation_id: &str, muted: bool) -> Result<()> {
        self.commands.set_muted(conversation_id, muted).await
    }

    /// In a large group, turns notifications for every message on or off for the current user.
    /// The choice shows at once; when the server does not take it, it goes back and the error is
    /// returned. Either way the conversation is announced as updated.
    pub async fn set_notify_all(&self, conversation_id: &str, enabled: bool) -> Result<()> {
        self.commands.set_notify_all(conversation_id, enabled).await
    }

    pub async fn set_archived(&self, conversation_id: &str, archived: bool) -> Result<()> {
        self.commands.set_archived(conversation_id, archived).await
    }

    pub async fn mark_unread(&self, conversation_id: &str) -> Result<u32> {
        self.commands.mark_unread(conversation_id).await
    }

    /// 设置会话草稿（本地）
    pub async fn update_draft(&self, conversation_id: &str, draft: Option<&str>) -> Result<()> {
        self.commands.update_draft(conversation_id, draft).await
    }

    /// 清空本地聊天记录并更新会话摘要。
    pub async fn clear_local_chat_history(&self, conversation_id: &str) -> Result<()> {
        self.commands
            .clear_local_chat_history(conversation_id)
            .await
    }

    /// Clear conversation history for the current account across devices.
    pub async fn clear_chat_history_for_self(&self, conversation_id: &str) -> Result<()> {
        self.commands
            .clear_chat_history_for_self(conversation_id)
            .await
    }
}

impl IMClient {
    pub fn conversation(&self) -> Result<ConversationApi> {
        Ok(ConversationApi::from_snapshot(
            self.runtime.connected_apis_sync()?.as_ref(),
        ))
    }

    pub async fn conversation_async(&self) -> Result<ConversationApi> {
        Ok(ConversationApi::from_snapshot(
            self.runtime.read_assembled_apis().await?.as_ref(),
        ))
    }
}
