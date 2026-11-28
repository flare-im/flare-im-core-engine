use super::*;

impl ViewEngine {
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
        self.with_timeline(&view_id, |view| ViewOpenResponse {
            view_id: view_id.clone(),
            revision: view.revision,
            snapshot: ViewSnapshot::Timeline(view.window.snapshot()),
        })
        .await
        .ok_or_else(|| CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.view.not_open"))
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
            (
                views.timelines.remove(view_id),
                views.conversation_lists.remove(view_id).is_some(),
            )
        };
        // 关时间线即清注意力前台——否则已关会话永远保持 P0，持续错误抢占收敛优先级。
        if let Some(registration) = &closed_timeline {
            self.inner
                .attention
                .close_timeline(&registration.window.conversation_id);
        }
        Ok(CloseViewResponse {
            closed: closed_timeline.is_some() || closed_list,
        })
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
