//! 视图的时间线读取：每次读都套上打开视图时会话 Facade 的守卫，换号或会话结束后不再读旧库。

use std::sync::Arc;

use crate::application::commands::session::SessionOperation;
use crate::application::queries::TimelineReader;
use crate::domain::timeline::model::TimelineSyncScope;
use crate::domain::{
    BootstrapHomeTimelineRequest, ConversationTimelineSnapshot, ConversationView,
    HomeTimelineSnapshot, IMMessage, OpenConversationTimelineRequest, TimelineCoverage,
    TimelineFreshness,
};
use crate::error::Result;
use crate::runtime::conversation::read_summaries::ReadSummaryService;

#[derive(Clone)]
pub(crate) struct TimelineReads {
    reader: Arc<TimelineReader>,
    session_guard: SessionOperation,
    read_summaries: Option<Arc<ReadSummaryService>>,
}

impl TimelineReads {
    pub(crate) fn new(reader: Arc<TimelineReader>, session_guard: SessionOperation) -> Self {
        Self {
            reader,
            session_guard,
            read_summaries: None,
        }
    }

    pub(crate) fn with_read_summaries(mut self, read_summaries: Arc<ReadSummaryService>) -> Self {
        self.read_summaries = Some(read_summaries);
        self
    }

    pub(super) async fn observe_visible_messages(&self, messages: &[IMMessage]) {
        if let Some(service) = &self.read_summaries {
            service.observe(messages.iter()).await;
        }
    }

    pub(crate) async fn get(&self, conversation_id: &str) -> Result<Option<ConversationView>> {
        self.session_guard
            .run(self.reader.get(conversation_id))
            .await
    }

    pub(crate) async fn get_multiple(
        &self,
        conversation_ids: &[String],
    ) -> Result<Vec<ConversationView>> {
        self.session_guard
            .run(self.reader.get_multiple(conversation_ids))
            .await
    }

    pub(crate) async fn bootstrap_home(
        &self,
        request: BootstrapHomeTimelineRequest,
    ) -> Result<HomeTimelineSnapshot> {
        self.session_guard
            .run_with_user(|user_id| async move {
                self.reader
                    .bootstrap_home(request, user_id.as_deref())
                    .await
            })
            .await
    }

    pub(crate) async fn freshness(&self, conversation_id: &str) -> Result<TimelineFreshness> {
        if conversation_id.is_empty() {
            return Ok(TimelineFreshness::default());
        }
        self.session_guard
            .run_with_user(|user_id| async move {
                self.reader
                    .freshness(
                        user_id.as_deref(),
                        TimelineSyncScope::Conversation(conversation_id),
                    )
                    .await
            })
            .await
    }

    pub(crate) async fn open_timeline(
        &self,
        request: OpenConversationTimelineRequest,
    ) -> Result<ConversationTimelineSnapshot> {
        self.session_guard
            .run(self.reader.open_timeline(request))
            .await
    }

    pub(crate) async fn timeline_paging_state(
        &self,
        conversation_id: &str,
    ) -> Result<(Option<ConversationView>, TimelineCoverage)> {
        self.session_guard
            .run(self.reader.timeline_paging_state(conversation_id))
            .await
    }

    pub(crate) async fn hydrate_timeline_messages(&self, messages: &mut [IMMessage]) -> Result<()> {
        self.reader.hydrate_timeline_messages(messages).await
    }

    pub(crate) async fn timeline_rows_in_range(
        &self,
        conversation_id: &str,
        from_seq: u64,
        before_seq: u64,
        limit: usize,
    ) -> Result<(Vec<IMMessage>, bool)> {
        self.session_guard
            .run(
                self.reader
                    .timeline_rows_in_range(conversation_id, from_seq, before_seq, limit),
            )
            .await
    }

    pub(crate) async fn local_unsent(&self, conversation_id: &str) -> Result<Vec<IMMessage>> {
        self.session_guard
            .run(self.reader.local_unsent(conversation_id))
            .await
    }

    pub(crate) async fn reload_timeline_window(
        &self,
        conversation_id: &str,
        oldest_seq: u64,
        limit: usize,
    ) -> Result<ConversationTimelineSnapshot> {
        self.session_guard
            .run(
                self.reader
                    .reload_timeline_window(conversation_id, oldest_seq, limit),
            )
            .await
    }

    pub(crate) async fn timeline_rows_after(
        &self,
        conversation_id: &str,
        after_seq: u64,
        to_seq: u64,
        limit: usize,
    ) -> Result<(Vec<IMMessage>, bool)> {
        self.session_guard
            .run(
                self.reader
                    .timeline_rows_after(conversation_id, after_seq, to_seq, limit),
            )
            .await
    }

    pub(crate) async fn timeline_rows_by_id(
        &self,
        client_msg_ids: &[String],
        server_ids: &[String],
    ) -> Result<Vec<IMMessage>> {
        self.session_guard
            .run(self.reader.timeline_rows_by_id(client_msg_ids, server_ids))
            .await
    }

    pub(crate) async fn find_message(&self, message_id: &str) -> Result<Option<IMMessage>> {
        self.session_guard
            .run(self.reader.find_message(message_id))
            .await
    }
}
