use super::*;

impl ViewEngine {
    /// 打开时间线视图。不带 `anchor` 时是最新窗口；带 `anchor` 时围绕目标消息打开
    /// （目标之前、之后各取半页），快照的 `anchorKey` 是目标行的行键。
    pub(crate) async fn open_timeline(
        &self,
        request: OpenTimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        // Keep the timeline-open future out of the nested session guard poll frames.
        let open = Box::pin(self.open_timeline_inner(request));
        self.session_guard.run(open).await
    }

    pub(super) async fn open_timeline_inner(
        &self,
        request: OpenTimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        let conversation_id = request.conversation_id.trim().to_string();
        let page_size = normalized_message_limit(request.message_limit);
        // Invocation order, not network completion order, decides which same-conversation view wins.
        let (view_id, order) = self.next_view_id("timeline");
        let freshness = self.inner.timeline.freshness(&conversation_id).await?;
        let anchor = request.anchor.filter(anchor_is_set);
        let mut cached_open = false;
        let (window, pending_seq) = match &anchor {
            Some(anchor) => {
                self.window_around(&conversation_id, page_size, anchor)
                    .await?
            }
            None => {
                let local = self.latest_window(&conversation_id, page_size).await?;
                let window = if local.oldest_seq().is_none() && local.has_older {
                    if let Some(mut cached) = self
                        .cached_history_window(&conversation_id, page_size)
                        .await?
                    {
                        cached_open = true;
                        cached.messages.extend(local.messages);
                        cached
                    } else {
                        local
                    }
                } else {
                    local
                };
                (window, None)
            }
        };
        let repair_first = cached_open
            || (window.attached_to_latest
                && window.anchor_key.is_none()
                && window.oldest_seq().is_none()
                && window.has_older);
        let snapshot = window.snapshot(freshness);
        let pending_anchor = anchor.zip(pending_seq).map(|(mut anchor, seq)| {
            // The target can disappear from local storage before a retry; preserve known seq > 0.
            if seq > 0 {
                anchor.seq = Some(seq);
            }
            PendingTimelineAnchor {
                anchor,
                seq,
                state: AnchorPullState::Waiting,
            }
        });
        let registered = self
            .register_timeline(
                view_id.clone(),
                TimelineViewRegistration {
                    page_size,
                    order,
                    revision: 1,
                    freshness,
                    window,
                    cached_open,
                    pending_anchor,
                },
            )
            .await;
        // Register before starting the foreground pull: its events must have a view to refresh.
        // A known local window still returns without waiting for this background freshness read.
        if registered && !conversation_id.is_empty() {
            self.inner
                .timeline
                .observe_visible_messages(&snapshot.messages)
                .await;
            self.prefetch_media(&view_id, &snapshot.messages);
            if pending_seq.is_some() {
                self.start_anchor_pull(&view_id, false).await;
            } else {
                self.spawn_foreground_pull(&conversation_id, repair_first);
            }
        }
        Ok(ViewOpenResponse {
            view_id,
            revision: 1,
            snapshot: ViewSnapshot::Timeline(snapshot),
        })
    }

    /// The newest cached segment below an unfilled head. Keep it detached until
    /// the gap is filled so opening offline never advances the read position.
    pub(super) async fn cached_history_window(
        &self,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<Option<TimelineWindow>> {
        let api = &self.inner.timeline;
        let before = i64::MAX as u64 - 1;
        let (mut messages, more) = api
            .timeline_rows_in_range(conversation_id, 1, before, page_size as usize)
            .await?;
        let Some(last_seq) = messages.first().map(|row| row.conversation_seq) else {
            return Ok(None);
        };
        let (conversation, coverage) = api.timeline_paging_state(conversation_id).await?;
        let start = coverage
            .range_containing(last_seq)
            .map_or(last_seq, |range| range.from);
        let row_count = messages.len();
        let visible_from = conversation.as_ref().map_or(start, |row| {
            start.max(row.visibility_floor().saturating_add(1))
        });
        messages.retain(|row| row.conversation_seq >= visible_from);
        let Some(oldest) = messages.last().map(|message| message.conversation_seq) else {
            return Ok(None);
        };
        let has_older = coverage.has_older(oldest, more || messages.len() < row_count);
        messages.sort_by(IMMessage::compare_for_timeline_asc);
        Ok(Some(TimelineWindow {
            conversation_id: conversation_id.to_string(),
            conversation,
            messages,
            has_older,
            attached_to_latest: false,
            anchor_key: None,
        }))
    }

    /// An empty latest covered range can contain only non-message events while an older visible
    /// message sits below a coverage gap. The sync cursor is already past that gap, so a forward
    /// sync cannot repair this first screen. Read one bounded historical page before declaring the
    /// conversation empty; pending rows alone are not a materialized history window either.
    ///
    /// Used by background repair and explicit jump-to-latest. The initial open reads only local data.
    pub(super) async fn open_latest_window(
        &self,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<TimelineWindow> {
        let window = self.latest_window(conversation_id, page_size).await?;
        self.complete_latest_window(window, page_size).await
    }

    async fn complete_latest_window(
        &self,
        window: TimelineWindow,
        page_size: u32,
    ) -> Result<TimelineWindow> {
        if window.oldest_seq().is_some() || !window.has_older {
            return Ok(window);
        }
        let conversation_id = &window.conversation_id;
        let page = match crate::runtime::executor::timeout(
            Duration::from_secs(crate::domain::config::model::defaults::REQUEST_TIMEOUT_SECS),
            self.read_older_page(conversation_id, None, page_size as usize),
        )
        .await
        {
            Ok(page) => page?,
            Err(_) => PageRead::older(Vec::new(), true).failed(CoreSdkError::localized(
                ErrorCode::NetworkTimeout,
                "sdk.view.timeline_timeout",
            )),
        };
        // A proof-only page can unlock rows already on disk. Re-read instead of relying on a
        // message-arrival event, and include a live message/pending send that arrived meanwhile.
        let window = self.latest_window(conversation_id, page_size).await?;
        if window.oldest_seq().is_none() && window.has_older {
            if let Some(error) = page.error {
                return Err(error);
            }
            return Err(CoreSdkError::localized(
                ErrorCode::ServiceUnavailable,
                "sdk.view.timeline_incomplete",
            ));
        }
        Ok(window)
    }

    /// I5：打开会话触发一次该会话定向补拉（fire-and-forget）。best-effort：
    /// 未接线/未连接时静默降级为纯 attention hint（等下一轮收敛）；single-flight 在途去重。
    pub(super) fn spawn_foreground_pull(&self, conversation_id: &str, repair_first: bool) {
        let Some(session_sync) = self.inner.session_sync.clone() else {
            return;
        };
        if !self.inner.foreground_pull.try_begin(conversation_id) {
            return;
        }
        let conversation_id = conversation_id.to_string();
        let inner = Arc::downgrade(&self.inner);
        let session_guard = self.session_guard.clone();
        spawn_background(async move {
            let _ = session_guard.run(async {
                if repair_first && let Some(inner) = inner.upgrade() {
                    let api = Self { inner, session_guard: session_guard.clone() };
                    api.repair_empty_foreground_windows(&conversation_id).await;
                }
                if let Err(error) = session_sync.request_message_sync(&conversation_id).await {
                    tracing::debug!(conversation_id = %conversation_id, %error, "foreground message sync failed");
                }
                if let Some(inner) = inner.upgrade() {
                    let api = Self { inner, session_guard: session_guard.clone() };
                    if !repair_first {
                        api.repair_empty_foreground_windows(&conversation_id).await;
                    }
                    // Catch local changes between the snapshot read and view registration.
                    api.reread_windows(&ViewRefreshTarget::conversation(&conversation_id)).await;
                }
                Ok(())
            }).await;
            if let Some(inner) = inner.upgrade() {
                inner.foreground_pull.finish(&conversation_id);
            }
        });
    }

    /// The foreground pull can discover history after an initially true-empty local snapshot.
    /// Resolve an empty latest window with the same bounded proof read as initial open; never
    /// replace a located window, a closed/replaced view, or live sent rows received meanwhile.
    pub(super) async fn repair_empty_foreground_windows(&self, conversation_id: &str) {
        let targets = self
            .timeline_views(|_, view| {
                (view.window.conversation_id == conversation_id
                    && (view.cached_open
                        || (view.window.attached_to_latest
                            && view.window.anchor_key.is_none()
                            && view.window.oldest_seq().is_none())))
                .then_some((view.page_size, view.cached_open))
            })
            .await;
        for (view_id, (page_size, cached_open)) in targets {
            let mut latest = match self.open_latest_window(conversation_id, page_size).await {
                Ok(latest) => latest,
                Err(error) => {
                    warn_refresh(&view_id, &error);
                    continue;
                }
            };
            let update = {
                let mut views = self.inner.views.write().await;
                let Some(view) = views.timelines.get_mut(&view_id) else {
                    continue;
                };
                if cached_open {
                    if !view.cached_open {
                        continue;
                    }
                } else {
                    if !view.window.attached_to_latest
                        || view.window.anchor_key.is_some()
                        || view.window.oldest_seq().is_some()
                    {
                        continue;
                    }
                    merge_live(&mut latest, &view.window.messages);
                }
                commit_timeline(&view_id, view, latest, CompareRows::All)
            };
            self.publish(update);
        }
    }

    /// 最新窗口：比最高已证实 seq 新的行与待发送行照收，其余的行必须落在接着最新的那段区间里。
    pub(super) async fn latest_window(
        &self,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<TimelineWindow> {
        let snapshot = self
            .inner
            .timeline
            .open_timeline(OpenConversationTimelineRequest {
                conversation_id: conversation_id.to_string(),
                message_limit: page_size,
            })
            .await?;
        Ok(TimelineWindow {
            conversation_id: conversation_id.to_string(),
            conversation: snapshot.conversation,
            messages: snapshot.messages,
            has_older: snapshot.has_more,
            attached_to_latest: true,
            anchor_key: None,
        })
    }

    async fn resolve_anchor_target(
        &self,
        conversation_id: &str,
        page_size: u32,
        anchor: &TimelineAnchor,
    ) -> Result<(Option<IMMessage>, std::result::Result<u64, (TimelineWindow, Option<u64>)>)> {
        let found = match anchor
            .message_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(message_id) => self
                .inner
                .timeline
                .find_message(message_id)
                .await?
                .filter(|message| message.conversation_id.trim() == conversation_id),
            None => None,
        };
        let resolved = match &found {
            Some(message) if message.conversation_seq > 0 => Ok(message.conversation_seq),
            Some(pending) => {
                let mut window = self.latest_window(conversation_id, page_size).await?;
                let key = pending.row_key();
                window.anchor_key = window
                    .messages
                    .iter()
                    .any(|message| message.row_key() == key)
                    .then_some(key);
                Err((window, None))
            }
            None => match anchor.seq.filter(|seq| *seq > 0) {
                Some(seq) => Ok(seq),
                None => {
                    let has_message_id = anchor
                        .message_id
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|id| !id.is_empty());
                    if !conversation_id.is_empty() && has_message_id {
                        let window = self.latest_window(conversation_id, page_size).await?;
                        Err((window, Some(0)))
                    } else {
                        return Err(CoreSdkError::localized(
                            ErrorCode::MessageNotFound,
                            "sdk.view.anchor_not_found",
                        ));
                    }
                }
            },
        };
        Ok((found, resolved))
    }

    /// Read the available local anchor window and return the seq to backfill if coverage is incomplete.
    pub(super) async fn window_around(
        &self,
        conversation_id: &str,
        page_size: u32,
        anchor: &TimelineAnchor,
    ) -> Result<(TimelineWindow, Option<u64>)> {
        let api = &self.inner.timeline;
        let (found, target_seq) = match self
            .resolve_anchor_target(conversation_id, page_size, anchor)
            .await?
        {
            (found, Ok(seq)) => (found, seq),
            (_, Err(early)) => return Ok(early),
        };

        let half = (page_size as u64 / 2).max(1);
        let (conversation, coverage) = api.timeline_paging_state(conversation_id).await?;
        let highest = coverage.highest_proven_seq().max(
            conversation
                .as_ref()
                .map_or(0, |conversation| conversation.max_seq),
        );
        let covered = coverage.range_containing(target_seq).is_some_and(|range| {
            range.from <= target_seq.saturating_sub(half).max(1)
                && (range.to >= target_seq.saturating_add(half) || range.to >= highest)
        });
        let half = half as usize;
        let (older, rows_below) = match coverage.range_containing(target_seq) {
            Some(range) => {
                api.timeline_rows_in_range(
                    conversation_id,
                    range.from,
                    target_seq.saturating_add(1),
                    half,
                )
                .await?
            }
            // 服务端没有证明目标所在的那一段：只放目标本身，两头都按还有。
            None => {
                let (rows, _) = api
                    .timeline_rows_in_range(
                        conversation_id,
                        target_seq,
                        target_seq.saturating_add(1),
                        1,
                    )
                    .await?;
                (rows, true)
            }
        };
        let (newer, rows_above, reaches_top) =
            match coverage.range_containing(target_seq.saturating_add(1)) {
                Some(range) => {
                    let (rows, more) = api
                        .timeline_rows_after(conversation_id, target_seq, range.to, half)
                        .await?;
                    (rows, more, range.to >= highest)
                }
                None => (Vec::new(), false, target_seq >= highest),
            };
        let attached = covered && !rows_above && reaches_top;
        let mut messages = older;
        messages.reverse();
        messages.extend(newer);
        let mut window = TimelineWindow {
            conversation_id: conversation_id.to_string(),
            conversation,
            messages,
            has_older: true,
            attached_to_latest: false,
            anchor_key: None,
        };
        let oldest = window.oldest_seq().unwrap_or(target_seq.saturating_add(1));
        window.has_older = coverage.has_older(oldest, rows_below);
        if attached {
            let top = window.newest_seq().unwrap_or(target_seq);
            let head = self.head_rows(conversation_id, top).await?;
            append_newer(&mut window, &head);
            window.attached_to_latest = true;
        }
        window.anchor_key = window
            .messages
            .iter()
            .find(|message| match &found {
                Some(target) => message.row_key() == target.row_key(),
                None => message.conversation_seq == target_seq,
            })
            .map(IMMessage::row_key);
        window.trim_older_end(MAX_TIMELINE_WINDOW_MESSAGES);
        Ok((window, (!covered).then_some(target_seq)))
    }

    /// 接上最新时窗口新的一端还要并入的行：`top` 之上的头部未证实行与待发送行。
    pub(super) async fn head_rows(
        &self,
        conversation_id: &str,
        top: u64,
    ) -> Result<Vec<IMMessage>> {
        Ok(self
            .inner
            .timeline
            .reload_timeline_window(
                conversation_id,
                top.saturating_add(1),
                MAX_TIMELINE_WINDOW_MESSAGES,
            )
            .await?
            .messages)
    }
}
