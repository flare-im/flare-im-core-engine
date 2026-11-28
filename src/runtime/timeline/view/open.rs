use super::*;

impl ViewEngine {
    /// 打开时间线视图。不带 `anchor` 时是最新窗口；带 `anchor` 时围绕目标消息打开
    /// （目标之前、之后各取半页），快照的 `anchorKey` 是目标行的行键。
    pub(crate) async fn open_timeline(
        &self,
        request: OpenTimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        self.session_guard
            .run(self.open_timeline_inner(request))
            .await
    }

    pub(super) async fn open_timeline_inner(
        &self,
        request: OpenTimelineViewRequest,
    ) -> Result<ViewOpenResponse> {
        let conversation_id = request.conversation_id.trim().to_string();
        let page_size = normalized_message_limit(request.message_limit);
        // Invocation order, not network completion order, decides which same-conversation view wins.
        let (view_id, order) = self.next_view_id("timeline");
        if !conversation_id.is_empty() {
            self.inner.attention.open_timeline(&conversation_id);
        }
        let mut cached_open = false;
        let window = match request.anchor.filter(anchor_is_set) {
            Some(anchor) => {
                self.window_around(&conversation_id, page_size, &anchor)
                    .await?
            }
            None => {
                let local = self.latest_window(&conversation_id, page_size).await?;
                if local.oldest_seq().is_none() && local.has_older {
                    if let Some(mut cached) = self
                        .cached_history_window(&conversation_id, page_size)
                        .await?
                    {
                        cached_open = true;
                        cached.messages.extend(local.messages);
                        cached
                    } else if local.messages.is_empty() {
                        self.complete_latest_window(local, page_size).await?
                    } else {
                        local
                    }
                } else {
                    local
                }
            }
        };
        let repair_first = cached_open
            || (window.attached_to_latest
                && window.anchor_key.is_none()
                && window.oldest_seq().is_none()
                && window.has_older);
        let snapshot = window.snapshot();
        let registered = self.inner.views.write().await.insert_timeline(
            view_id.clone(),
            TimelineViewRegistration {
                page_size,
                order,
                revision: 1,
                window,
                cached_open,
            },
        );
        // Register before starting the foreground pull: its events must have a view to refresh.
        // A known local window still returns without waiting for this background freshness read.
        if registered && !conversation_id.is_empty() {
            self.spawn_foreground_pull(&conversation_id, repair_first);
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
            start.max(crate::domain::sync_visibility_floor(row).saturating_add(1))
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
    /// Existing local history remains local-first. Unknown history uses the same page/fetch budget
    /// and visibility/coverage rules as load-older, without advancing the synchronization cursor.
    pub(super) async fn open_latest_window(
        &self,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<TimelineWindow> {
        let window = self.latest_window(conversation_id, page_size).await?;
        self.complete_latest_window(window, page_size).await
    }

    pub(super) async fn complete_latest_window(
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
            if repair_first && let Some(inner) = inner.upgrade() {
                // Local outbox rows already paint. Fill the missing history off the open path.
                let api = Self {
                    inner,
                    session_guard: session_guard.clone(),
                };
                api.repair_empty_foreground_windows(&conversation_id).await;
            }
            if let Err(error) = session_sync.request_message_sync(&conversation_id).await {
                tracing::debug!(
                    conversation_id = %conversation_id,
                    error = %error,
                    "前台定向补拉失败（best-effort，等常规收敛补齐）"
                );
            }
            if let Some(inner) = inner.upgrade() {
                // A local write/event may have completed after the initial snapshot was read
                // but before the view was registered. A completed pull (including a no-op)
                // closes that opening race without relying on another message arriving.
                let api = Self {
                    inner: inner.clone(),
                    session_guard,
                };
                if !repair_first {
                    api.repair_empty_foreground_windows(&conversation_id).await;
                }
                api.reread_windows(&ViewRefreshTarget::conversation(&conversation_id))
                    .await;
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

    /// 围绕目标消息的窗口。
    ///
    /// - 目标 seq：`messageId` 在本地找得到用本地的 seq，否则用调用方给的 `seq`；两者都没有时
    ///   `sdk.view.anchor_not_found`。目标是待发送行时它就在最新窗口里。
    /// - 本地 `[S - 半页, S + 半页]` 已被区间覆盖：直接读本地，不请求。
    /// - 否则并发发两个请求：以 `before = S + 1` 回填半页（证明 `[m, S]`），以 `after = S` 取
    ///   半页向新的同步页（证明 `[S + 1, M]`，不推进同步游标）。
    /// - 窗口新的一端接上最高已证实 seq 时接在最新，否则 `hasNewer`。
    pub(super) async fn window_around(
        &self,
        conversation_id: &str,
        page_size: u32,
        anchor: &TimelineAnchor,
    ) -> Result<TimelineWindow> {
        let api = &self.inner.timeline;
        let found = match anchor
            .message_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(message_id) => api
                .find_message(message_id)
                .await?
                .filter(|message| message.conversation_id.trim() == conversation_id),
            None => None,
        };
        let target_seq = match &found {
            Some(message) if message.conversation_seq > 0 => message.conversation_seq,
            Some(pending) => {
                let mut window = self.latest_window(conversation_id, page_size).await?;
                let key = pending.row_key();
                window.anchor_key = window
                    .messages
                    .iter()
                    .any(|message| message.row_key() == key)
                    .then_some(key);
                return Ok(window);
            }
            None => match anchor.seq.filter(|seq| *seq > 0) {
                Some(seq) => seq,
                None => {
                    return Err(CoreSdkError::localized(
                        ErrorCode::MessageNotFound,
                        "sdk.view.anchor_not_found",
                    ));
                }
            },
        };

        let half = (page_size as u64 / 2).max(1);
        let (_, coverage) = api.timeline_paging_state(conversation_id).await?;
        let covered = coverage.range_containing(target_seq).is_some_and(|range| {
            range.from <= target_seq.saturating_sub(half).max(1)
                && (range.to >= target_seq.saturating_add(half)
                    || range.to >= coverage.highest_proven_seq())
        });
        if !covered {
            let Some(sync) = self.inner.session_sync.as_ref() else {
                return Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "未配置同步",
                ));
            };
            let limit = i32::try_from(half).unwrap_or(i32::MAX);
            let (older, newer) = futures::future::join(
                sync.request_message_backfill_before_seq(
                    conversation_id,
                    target_seq.saturating_add(1),
                    limit,
                ),
                sync.request_message_page_after_seq_detached(conversation_id, target_seq, limit),
            )
            .await;
            older?;
            newer?;
        }

        let (conversation, coverage) = api.timeline_paging_state(conversation_id).await?;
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
        let highest = coverage.highest_proven_seq();
        let (newer, rows_above, reaches_top) = match coverage.range_containing(target_seq + 1) {
            Some(range) => {
                let (rows, more) = api
                    .timeline_rows_after(conversation_id, target_seq, range.to, half)
                    .await?;
                (rows, more, range.to >= highest)
            }
            None => (Vec::new(), false, target_seq >= highest),
        };
        let attached = !rows_above && reaches_top;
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
        Ok(window)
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
