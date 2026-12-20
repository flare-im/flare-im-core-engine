use std::sync::Arc;

use crate::application::commands::session::SessionOperation;
use crate::application::queries::{ConversationViewAssembler, TimelineReader};
use crate::domain::timeline::model::{ReadResult, TimelineSyncScope};
use crate::domain::{
    BootstrapHomeTimelineRequest, Conversation, ConversationListQuery,
    ConversationTimelineSnapshot, ConversationView, HomeTimelineSnapshot,
    OpenConversationTimelineRequest, PublicMediaPrefetch,
};
use crate::error::Result;
use crate::error::{CoreSdkError, ErrorCode};

#[derive(Clone)]
pub(crate) struct ConversationQueries {
    view_assembler: Arc<ConversationViewAssembler>,
    pub(crate) timeline: Arc<TimelineReader>,
    pub(crate) session_guard: SessionOperation,
    avatar_prefetch: Option<Arc<dyn PublicMediaPrefetch>>,
}

impl ConversationQueries {
    pub(crate) fn new(
        view_assembler: Arc<ConversationViewAssembler>,
        timeline: Arc<TimelineReader>,
        session_guard: SessionOperation,
    ) -> Self {
        Self {
            view_assembler,
            timeline,
            session_guard,
            avatar_prefetch: None,
        }
    }

    pub(crate) fn with_avatar_prefetch(
        mut self,
        prefetch: Option<Arc<dyn PublicMediaPrefetch>>,
    ) -> Self {
        self.avatar_prefetch = prefetch;
        self
    }

    pub(crate) fn with_session(mut self, session: SessionOperation) -> Self {
        self.session_guard = session;
        self
    }

    fn prefetch_missing_avatars(&self, views: &[ConversationView]) {
        let Some(prefetch) = &self.avatar_prefetch else {
            return;
        };
        let urls = views
            .iter()
            .filter(|row| row.avatar_local_path.is_none())
            .map(|row| row.avatar_url.trim())
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if !urls.is_empty() {
            prefetch.prefetch_public_media(urls);
        }
    }

    async fn read<T>(
        &self,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<ReadResult<T>> {
        self.session_guard
            .run_with_user(|user_id| async move {
                let freshness = self
                    .timeline
                    .freshness(user_id.as_deref(), TimelineSyncScope::Home)
                    .await?;
                Ok(ReadResult {
                    value: operation.await?,
                    freshness,
                })
            })
            .await
    }

    async fn read_views(
        &self,
        operation: impl std::future::Future<Output = Result<Vec<ConversationView>>>,
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        let result = self.read(operation).await?;
        self.prefetch_missing_avatars(&result.value);
        Ok(result)
    }

    pub(crate) async fn list(&self) -> Result<ReadResult<Vec<ConversationView>>> {
        self.read_views(self.view_assembler.list(false)).await
    }

    pub(crate) async fn list_by_query(
        &self,
        query: ConversationListQuery,
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        self.read_views(self.view_assembler.list_by_query(&query))
            .await
    }

    pub(crate) async fn list_including_archived(
        &self,
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        self.read_views(self.view_assembler.list(true)).await
    }

    pub(crate) async fn get(
        &self,
        conversation_id: &str,
    ) -> Result<ReadResult<Option<ConversationView>>> {
        self.read(self.timeline.get(conversation_id)).await
    }

    pub(crate) async fn member(
        &self,
        member: crate::domain::MemberRef,
    ) -> Result<ReadResult<Option<crate::domain::ConversationParticipantView>>> {
        if member.conversation_id.trim().is_empty() || member.user.user_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete member reference",
            ));
        }
        self.read(async {
            let conversation = self.timeline.get(&member.conversation_id).await?;
            Ok(conversation.and_then(|c| {
                c.participants
                    .into_iter()
                    .find(|p| p.user_id == member.user.user_id)
            }))
        })
        .await
    }

    pub(crate) async fn get_multiple(
        &self,
        conversation_ids: &[String],
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        self.read(self.timeline.get_multiple(conversation_ids))
            .await
    }

    pub(crate) async fn list_paginated(
        &self,
        cursor: Option<&str>,
        limit: Option<u32>,
    ) -> Result<ReadResult<Vec<ConversationView>>> {
        self.read_views(self.view_assembler.list_paginated(cursor, limit, false))
            .await
    }

    pub(crate) async fn list_raw(&self) -> Result<ReadResult<Vec<ConversationView>>> {
        self.read_views(async {
            let stored = self.view_assembler.list_raw().await?;
            Ok(self.view_assembler.hydrate_conversations(stored).await)
        })
        .await
    }

    pub(crate) async fn list_stored(&self) -> Result<ReadResult<Vec<Conversation>>> {
        self.read(self.view_assembler.list_raw()).await
    }

    /// Tab badge across all non-archived conversations, including mentions in muted conversations.
    pub(crate) async fn total_unread(&self) -> Result<ReadResult<u64>> {
        self.read(async {
            Ok(crate::domain::total_unread(
                &self.view_assembler.list_raw().await?,
            ))
        })
        .await
    }

    /// 读取本地会话摘要、未读总数和同步检查点。
    ///
    /// `total_unread` 按全部会话计（[`crate::domain::total_unread`]），先求和再截断首屏，不随首屏条数变化。
    pub(crate) async fn bootstrap_home(
        &self,
        request: BootstrapHomeTimelineRequest,
    ) -> Result<HomeTimelineSnapshot> {
        let snapshot = self
            .session_guard
            .run_with_user(|user_id| async move {
                self.timeline
                    .bootstrap_home(request, user_id.as_deref())
                    .await
            })
            .await?;
        self.prefetch_missing_avatars(&snapshot.conversations);
        Ok(snapshot)
    }

    /// 读取本地会话摘要和最近消息窗口。
    ///
    /// 窗口由新到旧取：比最高已证实 seq 新的行（刚由实时推送写入的头部未证实行）与待发送行照收，
    /// 其余的行必须落在接着最新的那一段已证实区间里，碰到区间外的行就停，不把隔着缺口的旧行
    /// 接到窗口下面。`has_more`（视图的 hasOlder）只由区间与窗口之下的本地行决定，不再按
    /// 「本地页装满没有」或「最旧一条是不是 seq 1」去猜。
    pub(crate) async fn open_timeline(
        &self,
        request: OpenConversationTimelineRequest,
    ) -> Result<ConversationTimelineSnapshot> {
        self.session_guard
            .run_with_user(|user_id| async move {
                let conversation_id = request.conversation_id.trim();
                let freshness = if conversation_id.is_empty() {
                    Default::default()
                } else {
                    self.timeline
                        .freshness(
                            user_id.as_deref(),
                            TimelineSyncScope::Conversation(conversation_id),
                        )
                        .await?
                };
                let mut snapshot = self.timeline.open_timeline(request).await?;
                snapshot.freshness = freshness;
                Ok(snapshot)
            })
            .await
    }
}
