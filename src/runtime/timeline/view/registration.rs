use super::*;

impl ViewEngine {
    pub(super) async fn register_timeline(
        &self,
        view_id: String,
        registration: TimelineViewRegistration,
    ) -> bool {
        let mut views = self.inner.views.write().await;
        let order = registration.order;
        let conversation_id = registration.window.conversation_id.clone();
        if !views.insert_timeline(view_id, registration) {
            return false;
        }
        if !conversation_id.is_empty() && order > views.foreground_order {
            views.foreground_order = order;
            self.inner.attention.open_timeline(conversation_id);
        }
        true
    }

    /// 视图当前的快照与版本号（宿主发现版本号不连续时整体替换用）。
    pub(crate) async fn timeline_snapshot(
        &self,
        request: TimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.session_guard
            .run(self.timeline_snapshot_inner(request))
            .await
    }

    pub(super) async fn timeline_snapshot_inner(
        &self,
        request: TimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        let view_id = required_view_id(&request.view_id)?;
        let not_open = || CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.view.not_open");
        let (revision, snapshot) = self
            .with_timeline(&view_id, |view| (view.revision, view.snapshot()))
            .await
            .ok_or_else(not_open)?;
        Ok(ViewOpenResponse {
            view_id,
            revision,
            snapshot: ViewSnapshot::Timeline(snapshot),
        })
    }

    pub(crate) async fn open_conversation_list(
        &self,
        request: OpenConversationListViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.session_guard
            .run(self.open_conversation_list_inner(request))
            .await
    }

    pub(super) async fn open_conversation_list_inner(
        &self,
        request: OpenConversationListViewRequest,
    ) -> Result<ViewOpenResponse> {
        let request = OpenConversationListViewRequest {
            conversation_limit: normalized_conversation_limit(request.conversation_limit),
        };
        let snapshot = self.conversation_list_snapshot(&request).await?;
        let (view_id, order) = self.next_view_id("conversation_list");
        self.inner.views.write().await.insert_conversation_list(
            view_id.clone(),
            ConversationListViewRegistration {
                request,
                order,
                revision: 1,
                last_snapshot: snapshot.clone(),
            },
        );
        self.prefetch_avatars(&snapshot.conversations);
        Ok(ViewOpenResponse {
            view_id,
            revision: 1,
            snapshot: ViewSnapshot::ConversationList(snapshot),
        })
    }

    pub(crate) async fn close(&self, request: CloseViewRequest) -> Result<CloseViewResponse> {
        self.session_guard.run(self.close_inner(request)).await
    }

    pub(super) async fn close_inner(&self, request: CloseViewRequest) -> Result<CloseViewResponse> {
        let view_id = request.view_id.trim();
        if view_id.is_empty() {
            return Ok(CloseViewResponse { closed: false });
        }
        let (closed_timeline, closed_list) = {
            let mut views = self.inner.views.write().await;
            let timeline = views.timelines.remove(view_id);
            if let Some(registration) = &timeline
                && registration.order == views.foreground_order
            {
                self.inner
                    .attention
                    .close_timeline(&registration.window.conversation_id);
            }
            (
                timeline.is_some(),
                views.conversation_lists.remove(view_id).is_some(),
            )
        };
        if closed_timeline {
            self.stop_prefetch(view_id);
        }
        Ok(CloseViewResponse {
            closed: closed_timeline || closed_list,
        })
    }

    pub(super) async fn with_timeline_for_paging<T>(
        &self,
        view_id: &str,
        read: impl FnOnce(&TimelineViewRegistration) -> T,
    ) -> Option<T> {
        let mut views = self.inner.views.write().await;
        let view = views.timelines.get_mut(view_id)?;
        view.pending_anchor = None;
        Some(read(view))
    }

    pub(super) async fn with_timeline<T>(
        &self,
        view_id: &str,
        read: impl FnOnce(&TimelineViewRegistration) -> T,
    ) -> Option<T> {
        self.inner
            .views
            .read()
            .await
            .timelines
            .get(view_id)
            .map(read)
    }
}
