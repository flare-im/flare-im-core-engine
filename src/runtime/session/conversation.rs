//! 会话 Facade — 直接编排会话读写 usecase，并在关键写操作后发布会话域事件。
//!
//! **边界**：会话列表、置顶、免打扰、归档、已读/未读、草稿均属 IM core 域；
//! 业务扩展只经公开 API 与扩展点接入，不得在此重复实现会话逻辑。

use std::sync::Arc;

use crate::application::commands::ConversationCommandUseCase;
use crate::application::queries::{
    ConversationViewAssembler, MessageViewAssembler, TimelineReader,
};
use crate::domain::TimelineCoverageStore;
use crate::domain::conversation::model::ConversationType;
use crate::domain::{
    BootstrapHomeTimelineRequest, Conversation, ConversationListQuery,
    ConversationTimelineSnapshot, HomeTimelineSnapshot, OpenConversationTimelineRequest,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{ConversationEvent, EventBus, SdkEvent};
use crate::runtime::session::CurrentUserIdStore;

/// 会话命令与查询入口（直接委托 application usecases；部分写操作经 `EventBus` 推事件）。
#[derive(Clone)]
pub struct ConversationApi {
    command_use_case: Arc<ConversationCommandUseCase>,
    view_assembler: Arc<ConversationViewAssembler>,
    timeline: Arc<TimelineReader>,
    bus: EventBus,
    session_guard: crate::runtime::session::guard::SessionGuard,
}

impl ConversationApi {
    pub(crate) fn for_session(mut self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        self.session_guard.bind(watch);
        self
    }

    /// 视图用的时间线读取，连同本 Facade 此刻的会话守卫。
    pub(crate) fn timeline_reads(&self) -> crate::runtime::timeline::view::TimelineReads {
        crate::runtime::timeline::view::TimelineReads::new(
            self.timeline.clone(),
            self.session_guard.clone(),
        )
    }

    pub fn new(
        command_use_case: Arc<ConversationCommandUseCase>,
        view_assembler: Arc<ConversationViewAssembler>,
        message_view_assembler: Arc<MessageViewAssembler>,
        timeline_coverage: Arc<dyn TimelineCoverageStore>,
        bus: EventBus,
        current_user_id: CurrentUserIdStore,
    ) -> Self {
        let timeline = Arc::new(TimelineReader::new(
            view_assembler.clone(),
            message_view_assembler,
            timeline_coverage,
        ));
        Self {
            command_use_case,
            view_assembler,
            timeline,
            bus,
            session_guard: crate::runtime::session::guard::SessionGuard::new(
                current_user_id,
                "conversation",
            ),
        }
    }

    pub async fn current_user_id(&self) -> Result<String> {
        self.session_guard
            .run(self.command_use_case.current_user_id())
            .await
    }

    /// 获取或创建单个会话：有则返回，无则创建并落库后返回，保证 list() 能立即看到新会话。
    /// 新建时 `channel_id` 恒为入参 `source_id`（与类型无关）。
    pub async fn get_one(
        &self,
        source_id: &str,
        conversation_type: &ConversationType,
    ) -> Result<Conversation> {
        self.session_guard
            .run(async {
                let conversation = self
                    .command_use_case
                    .get_one(source_id, conversation_type, true)
                    .await?;
                Ok(self.view_assembler.hydrate_conversation(conversation).await)
            })
            .await
    }

    /// 通过用户 ID 列表获取或创建群聊。本机会话会保存成员 ID，发送群消息时用于服务端补齐参与者。
    pub async fn get_group_by_user_ids(
        &self,
        user_ids: &[String],
        display_name: Option<&str>,
    ) -> Result<Conversation> {
        self.session_guard
            .run(async {
                let conversation = self
                    .command_use_case
                    .get_group_by_user_ids(user_ids, display_name)
                    .await?;
                Ok(self.view_assembler.hydrate_conversation(conversation).await)
            })
            .await
    }

    pub async fn list(&self) -> Result<Vec<Conversation>> {
        self.session_guard
            .run(async { self.view_assembler.list(false).await })
            .await
    }

    /// 飞书式会话筛选：未读、@我、单聊/群聊、置顶、免打扰、归档、草稿、标记消息所在会话等。
    pub async fn list_by_query(&self, query: ConversationListQuery) -> Result<Vec<Conversation>> {
        self.session_guard
            .run(async { self.view_assembler.list_by_query(&query).await })
            .await
    }

    /// 含已归档会话的完整列表（飞书「已完成」视图等）
    pub async fn list_including_archived(&self) -> Result<Vec<Conversation>> {
        self.session_guard
            .run(async { self.view_assembler.list(true).await })
            .await
    }

    pub async fn get(&self, conversation_id: &str) -> Result<Option<Conversation>> {
        self.session_guard
            .run(self.timeline.get(conversation_id))
            .await
    }

    /// 会话里的一名成员：服务端同步的参与者事实，名称按读取会话时的投影给出；
    /// 未装资料 provider 时名称为结构化的「无名」。不在会话中返回 None。
    pub async fn member(
        &self,
        member: crate::domain::MemberRef,
    ) -> Result<Option<crate::domain::ConversationParticipant>> {
        if member.conversation_id.trim().is_empty() || member.user.user_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete member reference",
            ));
        }
        let conversation = self.get(&member.conversation_id).await?;
        Ok(conversation.and_then(|c| {
            c.participants
                .into_iter()
                .find(|p| p.user_id == member.user.user_id)
        }))
    }

    /// 批量获取会话（按 id 列表，不存在的跳过）
    pub async fn get_multiple(&self, conversation_ids: &[String]) -> Result<Vec<Conversation>> {
        self.session_guard
            .run(self.timeline.get_multiple(conversation_ids))
            .await
    }

    /// 分页会话列表（cursor 为会话 id 表示从此之后开始，limit 为条数）
    pub async fn list_paginated(
        &self,
        cursor: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Vec<Conversation>> {
        self.session_guard
            .run(async {
                self.view_assembler
                    .list_paginated(cursor, limit, false)
                    .await
            })
            .await
    }

    pub async fn list_raw(&self) -> Result<Vec<Conversation>> {
        self.session_guard
            .run(async { self.view_assembler.list_raw().await })
            .await
    }

    /// 未读总数（Tab 角标）：全部会话按 [`crate::domain::total_unread`] 的口径求和——已归档不计，
    /// 免打扰只计「@我」。宿主的角标只读这个数，不再自己对会话列表求和。
    pub async fn total_unread(&self) -> Result<u64> {
        self.session_guard
            .run(async {
                Ok(crate::domain::total_unread(
                    &self.view_assembler.list_raw().await?,
                ))
            })
            .await
    }

    /// SDK 统一首页快照：会话查询会在仓储层修复本地消息投影，业务端无需自行回写 lastMessage。
    ///
    /// `total_unread` 按全部会话计（[`crate::domain::total_unread`]），先求和再截断首屏，不随首屏条数变化。
    pub async fn bootstrap_home(
        &self,
        request: BootstrapHomeTimelineRequest,
    ) -> Result<HomeTimelineSnapshot> {
        self.session_guard
            .run(self.timeline.bootstrap_home(request))
            .await
    }

    /// SDK 统一会话快照：读取最近消息窗口，并依赖 conversation.get 的投影修复返回一致会话摘要。
    ///
    /// 窗口由新到旧取：比最高已证实 seq 新的行（刚由实时推送写入的头部未证实行）与待发送行照收，
    /// 其余的行必须落在接着最新的那一段已证实区间里，碰到区间外的行就停，不把隔着缺口的旧行
    /// 接到窗口下面。`has_more`（视图的 hasOlder）只由区间与窗口之下的本地行决定，不再按
    /// 「本地页装满没有」或「最旧一条是不是 seq 1」去猜。
    pub async fn open_timeline(
        &self,
        request: OpenConversationTimelineRequest,
    ) -> Result<ConversationTimelineSnapshot> {
        self.session_guard
            .run(self.timeline.open_timeline(request))
            .await
    }

    pub async fn mark_read(&self, conversation_id: &str, read_seq: u64) -> Result<()> {
        self.session_guard
            .run(async {
                let unread_count = self
                    .command_use_case
                    .mark_read(conversation_id, read_seq)
                    .await?;
                self.bus.publish(SdkEvent::Conversation(
                    ConversationEvent::UnreadCountChanged {
                        conversation_id: conversation_id.to_string(),
                        unread_count,
                    },
                ));
                Ok(())
            })
            .await
    }

    pub async fn delete(&self, conversation_id: &str) -> Result<()> {
        self.session_guard
            .run(async {
                self.command_use_case.delete(conversation_id).await?;
                self.bus
                    .publish(SdkEvent::Conversation(ConversationEvent::Deleted {
                        conversation_id: conversation_id.to_string(),
                    }));
                Ok(())
            })
            .await
    }

    pub async fn set_pinned(&self, conversation_id: &str, pinned: bool) -> Result<()> {
        self.session_guard
            .run(async {
                self.command_use_case
                    .set_pinned(conversation_id, pinned)
                    .await?;
                self.publish_updated(conversation_id);
                Ok(())
            })
            .await
    }

    pub async fn set_muted(&self, conversation_id: &str, muted: bool) -> Result<()> {
        self.session_guard
            .run(async {
                self.command_use_case
                    .set_muted(conversation_id, muted)
                    .await?;
                self.publish_updated(conversation_id);
                Ok(())
            })
            .await
    }

    /// In a large group, turns notifications for every message on or off for the current user.
    /// The choice shows at once; when the server does not take it, it goes back and the error is
    /// returned. Either way the conversation is announced as updated.
    pub async fn set_notify_all(&self, conversation_id: &str, enabled: bool) -> Result<()> {
        self.session_guard
            .run(async {
                let result = self
                    .command_use_case
                    .set_notify_all(conversation_id, enabled)
                    .await;
                self.publish_updated(conversation_id);
                result
            })
            .await
    }

    pub async fn set_archived(&self, conversation_id: &str, archived: bool) -> Result<()> {
        self.session_guard
            .run(async {
                self.command_use_case
                    .set_archived(conversation_id, archived)
                    .await?;
                self.publish_updated(conversation_id);
                Ok(())
            })
            .await
    }

    pub async fn mark_unread(&self, conversation_id: &str) -> Result<u32> {
        self.session_guard
            .run(async {
                let unread_count = self.command_use_case.mark_unread(conversation_id).await?;
                self.bus.publish(SdkEvent::Conversation(
                    ConversationEvent::UnreadCountChanged {
                        conversation_id: conversation_id.to_string(),
                        unread_count,
                    },
                ));
                Ok(unread_count)
            })
            .await
    }

    /// 设置会话草稿（本地）
    pub async fn update_draft(&self, conversation_id: &str, draft: Option<&str>) -> Result<()> {
        self.session_guard
            .run(async {
                self.command_use_case
                    .update_draft(conversation_id, draft)
                    .await?;
                self.publish_updated(conversation_id);
                Ok(())
            })
            .await
    }

    /// 清空本地聊天记录并更新会话摘要。
    pub async fn clear_local_chat_history(&self, conversation_id: &str) -> Result<()> {
        self.session_guard
            .run(async {
                self.command_use_case
                    .clear_local_chat_history(conversation_id)
                    .await?;
                self.publish_updated(conversation_id);
                Ok(())
            })
            .await
    }

    /// Clear conversation history for the current account across devices.
    pub async fn clear_chat_history_for_self(&self, conversation_id: &str) -> Result<()> {
        self.session_guard
            .run(async {
                self.command_use_case
                    .clear_chat_history_for_self(conversation_id)
                    .await?;
                self.bus
                    .publish(SdkEvent::Conversation(ConversationEvent::Synced {
                        conversation_ids: vec![conversation_id.to_string()],
                    }));
                Ok(())
            })
            .await
    }

    fn publish_updated(&self, conversation_id: &str) {
        self.bus
            .publish(SdkEvent::Conversation(ConversationEvent::Updated {
                conversation_id: conversation_id.to_string(),
            }));
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/session/conversation/open_timeline_tests.rs"]
mod open_timeline_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/session/conversation/total_unread_tests.rs"]
mod total_unread_tests;
