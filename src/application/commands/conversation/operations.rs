use std::sync::Arc;

use crate::application::commands::ConversationCommandUseCase;
use crate::application::commands::session::SessionOperation;
use crate::application::queries::ConversationViewAssembler;
use crate::domain::ConversationView;
use crate::domain::conversation::model::ConversationType;
use crate::error::Result;
use crate::events::{ConversationEvent, EventBus, SdkEvent};

#[derive(Clone)]
pub(crate) struct ConversationCommands {
    command_use_case: Arc<ConversationCommandUseCase>,
    view_assembler: Arc<ConversationViewAssembler>,
    bus: EventBus,
    session_guard: SessionOperation,
}

impl ConversationCommands {
    pub(crate) fn new(
        command_use_case: Arc<ConversationCommandUseCase>,
        view_assembler: Arc<ConversationViewAssembler>,
        bus: EventBus,
        session_guard: SessionOperation,
    ) -> Self {
        Self {
            command_use_case,
            view_assembler,
            bus,
            session_guard,
        }
    }

    pub(crate) fn with_session(mut self, session: SessionOperation) -> Self {
        self.session_guard = session;
        self
    }

    pub(crate) async fn current_user_id(&self) -> Result<String> {
        self.session_guard
            .run(self.command_use_case.current_user_id())
            .await
    }

    /// 获取或创建单个会话：有则返回，无则创建并落库后返回，保证 list() 能立即看到新会话。
    /// 新建时 `channel_id` 恒为入参 `source_id`（与类型无关）。
    pub(crate) async fn get_or_create(
        &self,
        source_id: &str,
        conversation_type: &ConversationType,
    ) -> Result<ConversationView> {
        self.session_guard
            .run(async {
                let conversation = self
                    .command_use_case
                    .get_or_create(source_id, conversation_type)
                    .await?;
                Ok(self.view_assembler.hydrate_conversation(conversation).await)
            })
            .await
    }

    /// 通过用户 ID 列表获取或创建群聊。本机会话会保存成员 ID，发送群消息时用于服务端补齐参与者。
    pub(crate) async fn get_or_create_group_by_user_ids(
        &self,
        user_ids: &[String],
        display_name: Option<&str>,
    ) -> Result<ConversationView> {
        self.session_guard
            .run(async {
                let conversation = self
                    .command_use_case
                    .get_or_create_group_by_user_ids(user_ids, display_name)
                    .await?;
                Ok(self.view_assembler.hydrate_conversation(conversation).await)
            })
            .await
    }

    pub(crate) async fn mark_read(&self, conversation_id: &str, read_seq: u64) -> Result<()> {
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

    pub(crate) async fn delete(&self, conversation_id: &str) -> Result<()> {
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

    pub(crate) async fn set_pinned(&self, conversation_id: &str, pinned: bool) -> Result<()> {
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

    pub(crate) async fn set_muted(&self, conversation_id: &str, muted: bool) -> Result<()> {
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
    pub(crate) async fn set_notify_all(&self, conversation_id: &str, enabled: bool) -> Result<()> {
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

    pub(crate) async fn set_archived(&self, conversation_id: &str, archived: bool) -> Result<()> {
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

    pub(crate) async fn mark_unread(&self, conversation_id: &str) -> Result<u32> {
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
    pub(crate) async fn update_draft(
        &self,
        conversation_id: &str,
        draft: Option<&str>,
    ) -> Result<()> {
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
    pub(crate) async fn clear_local_chat_history(&self, conversation_id: &str) -> Result<()> {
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
    pub(crate) async fn clear_chat_history_for_self(&self, conversation_id: &str) -> Result<()> {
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
