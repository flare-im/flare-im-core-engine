//! 视图的时间线读取：每次读都套上打开视图时会话 Facade 的守卫，换号或会话结束后不再读旧库。

use std::sync::Arc;

use crate::application::queries::TimelineReader;
use crate::domain::{
    BootstrapHomeTimelineRequest, Conversation, ConversationTimelineSnapshot, HomeTimelineSnapshot,
    IMMessage, OpenConversationTimelineRequest, TimelineCoverage,
};
use crate::error::Result;
use crate::runtime::session::guard::SessionGuard;

#[derive(Clone)]
pub(crate) struct TimelineReads {
    reader: Arc<TimelineReader>,
    session_guard: SessionGuard,
}

impl TimelineReads {
    pub(crate) fn new(reader: Arc<TimelineReader>, session_guard: SessionGuard) -> Self {
        Self {
            reader,
            session_guard,
        }
    }

    pub(crate) async fn get(&self, conversation_id: &str) -> Result<Option<Conversation>> {
        self.session_guard
            .run(self.reader.get(conversation_id))
            .await
    }

    pub(crate) async fn get_multiple(
        &self,
        conversation_ids: &[String],
    ) -> Result<Vec<Conversation>> {
        self.session_guard
            .run(self.reader.get_multiple(conversation_ids))
            .await
    }

    pub(crate) async fn bootstrap_home(
        &self,
        request: BootstrapHomeTimelineRequest,
    ) -> Result<HomeTimelineSnapshot> {
        self.session_guard
            .run(self.reader.bootstrap_home(request))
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
    ) -> Result<(Option<Conversation>, TimelineCoverage)> {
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
