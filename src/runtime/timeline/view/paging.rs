use super::*;

impl ViewEngine {
    /// 往旧翻一页。窗口最旧一行为 `O`、页大小 `L`：
    ///
    /// 1. `O-1` 落在某段区间 `[r, ..]` 里：读本地 seq 在 `[r, O-1]` 内、由新到旧的 `L` 行；
    ///    不够 `L` 行而 `r = 1` 就是到了起点；`r > 1` 则以 `before = r` 回填缺的行数，区间扩展后
    ///    在新的区间内接着读。
    /// 2. 区间之外先读取能直接接上窗口的本地连续行，再从第一个缺失位置请求回填。
    /// 3. 断网时返回已经读取的连续行。如果一条也接不上，显示缺口下面独立的一段本地历史；
    ///    将窗口标为脱离最新，让向新翻页仍能补齐缺口。其他回填错误保留已有行，并交给宿主。
    /// 4. 窗口里没有已发送的行：以会话已知最新 seq 之上一位为 `O`。
    ///
    /// 并入的行只经 `view.updated` 推出；返回值只有并入了几行与包含这一页的版本号。
    /// 往旧翻超过窗口上限时从新的一端裁掉，窗口随之脱离最新。
    pub(crate) async fn load_older_timeline(
        &self,
        request: LoadOlderTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.session_guard
            .run(self.load_older_timeline_inner(request))
            .await
    }

    pub(super) async fn load_older_timeline_inner(
        &self,
        request: LoadOlderTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        let view_id = required_view_id(&request.view_id)?;
        let page_limit = normalized_message_limit(request.message_limit) as usize;
        // view 已关闭（用户切走会话 / silent_refresh 替换了 view）是无害竞态：
        // 加载更多历史对已关闭的 timeline 无意义，静默返回而非报错打断 UI。
        let Some((conversation_id, oldest_seq)) = self
            .with_timeline(&view_id, |view| {
                (
                    view.window.conversation_id.clone(),
                    view.window.oldest_seq(),
                )
            })
            .await
        else {
            return Ok(closed_page(view_id));
        };

        let page = self
            .read_older_page(&conversation_id, oldest_seq, page_limit)
            .await?;

        let (loaded_count, revision, update) = {
            let mut views = self.inner.views.write().await;
            // 网络往返期间 view 被关闭同属无害竞态（拉到的历史丢弃即可，用户已切走）。
            let Some(registration) = views.timelines.get_mut(&view_id) else {
                return Ok(closed_page(view_id));
            };
            // 窗口在往返期间被整体换掉（回到最新、清空记录）：这一页接不到新窗口下面。
            if registration.window.oldest_seq() != oldest_seq {
                (0, registration.revision, None)
            } else {
                let mut next = registration.window.clone();
                if page.detached {
                    next.messages.clear();
                    next.attached_to_latest = false;
                    next.anchor_key = None;
                    registration.cached_open = false;
                }
                let loaded = prepend_older(&mut next, &page.messages);
                next.has_older = page.has_older;
                next.trim_newer_end(MAX_TIMELINE_WINDOW_MESSAGES);
                let update = commit_timeline(&view_id, registration, next, CompareRows::None);
                (loaded, registration.revision, update)
            }
        };
        self.publish(update);
        if let Some(error) = page.error {
            return Err(error);
        }
        Ok(TimelineViewPageResponse {
            view_id,
            loaded_count,
            revision,
        })
    }

    /// 读窗口之下的一页，优先使用本地行。完整规则见 [`Self::load_older_timeline`]。
    pub(super) async fn read_older_page(
        &self,
        conversation_id: &str,
        oldest_seq: Option<u64>,
        limit: usize,
    ) -> Result<PageRead> {
        let api = &self.inner.timeline;
        let (conversation, mut coverage) = api.timeline_paging_state(conversation_id).await?;
        let visible_from = conversation
            .as_ref()
            .map(crate::domain::sync_visibility_floor)
            .unwrap_or(0)
            .saturating_add(1);
        let window_oldest = match oldest_seq {
            Some(seq) => seq,
            None => conversation
                .as_ref()
                .map(|conversation| conversation.max_seq)
                .unwrap_or(0)
                .max(coverage.highest_proven_seq())
                .saturating_add(1),
        };
        let mut messages: Vec<IMMessage> = Vec::with_capacity(limit);
        let mut backfills = 0;
        loop {
            let lowest = messages
                .last()
                .map(|message| message.conversation_seq)
                .unwrap_or(window_oldest);
            if lowest <= visible_from {
                return Ok(PageRead::older(messages, false));
            }
            let before = match coverage.range_containing(lowest - 1) {
                Some(range) => {
                    let (rows, more) = api
                        .timeline_rows_in_range(
                            conversation_id,
                            range.from.max(visible_from),
                            lowest,
                            limit - messages.len(),
                        )
                        .await?;
                    messages.extend(rows);
                    if messages.len() >= limit || range.from <= visible_from {
                        let oldest = messages
                            .last()
                            .map(|message| message.conversation_seq)
                            .unwrap_or(lowest);
                        return Ok(PageRead::older(messages, coverage.has_older(oldest, more)));
                    }
                    range.from
                }
                None => lowest,
            };
            if backfills == MAX_FETCHES_PER_PAGE {
                return Ok(PageRead::older(messages, true));
            }
            // Older clients can have durable rows without a coverage entry.
            // A materialized adjacent sequence fills that one position for
            // this read. Leave the persisted coverage for server proofs.
            let (cached, more) = if oldest_seq.is_some() {
                api.timeline_rows_in_range(
                    conversation_id,
                    visible_from,
                    before,
                    limit - messages.len(),
                )
                .await?
            } else {
                // First-screen repair needs server coverage before rereading
                // the latest window can discover these durable rows.
                (Vec::new(), false)
            };
            let mut expected = before - 1;
            let adjacent = cached
                .iter()
                .take_while(|row| {
                    if row.conversation_seq != expected {
                        return false;
                    }
                    expected -= 1;
                    true
                })
                .count();
            if adjacent > 0 {
                messages.extend(cached.into_iter().take(adjacent));
                if messages.len() == limit {
                    return Ok(PageRead::older(messages, expected >= visible_from));
                }
                continue;
            }
            backfills += 1;
            if let Err(error) = self
                .backfill_before(conversation_id, before, limit - messages.len())
                .await
            {
                if matches!(
                    error.code(),
                    Some(ErrorCode::NotConnected | ErrorCode::NetworkUnreachable)
                ) {
                    if !messages.is_empty() {
                        return Ok(PageRead::older(messages, true));
                    }
                    if oldest_seq.is_some()
                        && let Some(newest) = cached.first()
                    {
                        let lower = coverage
                            .range_containing(newest.conversation_seq)
                            .map_or(newest.conversation_seq, |range| range.from);
                        let mut lower = lower;
                        let count = cached
                            .iter()
                            .take_while(|row| {
                                if row.conversation_seq < lower.saturating_sub(1) {
                                    return false;
                                }
                                lower = lower.min(row.conversation_seq);
                                true
                            })
                            .count();
                        let hidden = count < cached.len();
                        let mut page = PageRead::older(
                            cached.into_iter().take(count).collect(),
                            coverage.has_older(lower, more || hidden),
                        );
                        page.detached = true;
                        return Ok(page);
                    }
                }
                return Ok(PageRead::older(messages, true).failed(error));
            }
            let (_, extended) = api.timeline_paging_state(conversation_id).await?;
            let progressed = extended.range_containing(before - 1).is_some();
            coverage = extended;
            if !progressed {
                // 服务端没有证明任何东西（不该发生）：不再重复请求，留给下一次往旧翻页。
                return Ok(PageRead::older(messages, true));
            }
        }
    }

    pub(super) async fn backfill_before(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: usize,
    ) -> Result<()> {
        let Some(sync) = &self.inner.session_sync else {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "未配置同步",
            ));
        };
        sync.request_message_backfill_before_seq(conversation_id, before_seq, limit.max(1) as i32)
            .await
            .map(|_| ())
    }

    /// 往新翻一页，与 [`Self::load_older_timeline`] 对称：在覆盖 `N+1` 的区间内读本地更新的行，
    /// 碰到区间边界就取一页向新的同步页（不推进同步游标）；窗口新的一端接上最高已证实 seq 时
    /// 接在最新，此后实时消息追加进来。取页失败时先并入已经读到的连续行，再返回错误。
    /// 已经接在最新时什么也不做。往新翻超过窗口上限时从旧的一端裁掉。
    pub(crate) async fn load_newer_timeline(
        &self,
        request: LoadNewerTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.session_guard
            .run(self.load_newer_timeline_inner(request))
            .await
    }

    pub(super) async fn load_newer_timeline_inner(
        &self,
        request: LoadNewerTimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        let view_id = required_view_id(&request.view_id)?;
        let page_limit = normalized_message_limit(request.message_limit) as usize;
        let Some((conversation_id, newest_seq, attached, revision, page_size)) = self
            .with_timeline(&view_id, |view| {
                (
                    view.window.conversation_id.clone(),
                    view.window.newest_seq(),
                    view.window.attached_to_latest,
                    view.revision,
                    view.page_size,
                )
            })
            .await
        else {
            return Ok(closed_page(view_id));
        };
        if attached {
            return Ok(TimelineViewPageResponse {
                view_id,
                loaded_count: 0,
                revision,
            });
        }
        let Some(newest_seq) = newest_seq else {
            // 脱离最新却没有已发送的行（不该出现）：直接回到最新。
            return self
                .jump_to_latest_inner(view_id, &conversation_id, page_size)
                .await;
        };

        let page = self
            .read_newer_page(&conversation_id, newest_seq, page_limit)
            .await?;

        let (loaded_count, revision, update) = {
            let mut views = self.inner.views.write().await;
            let Some(registration) = views.timelines.get_mut(&view_id) else {
                return Ok(closed_page(view_id));
            };
            if registration.window.attached_to_latest
                || registration.window.newest_seq() != Some(newest_seq)
            {
                (0, registration.revision, None)
            } else {
                let mut next = registration.window.clone();
                let mut loaded = append_newer(&mut next, &page.messages);
                if page.reached_latest {
                    loaded += append_newer(&mut next, &page.head);
                    next.attached_to_latest = true;
                }
                next.trim_older_end(MAX_TIMELINE_WINDOW_MESSAGES);
                let update = commit_timeline(&view_id, registration, next, CompareRows::None);
                (loaded, registration.revision, update)
            }
        };
        self.publish(update);
        if let Some(error) = page.error {
            return Err(error);
        }
        Ok(TimelineViewPageResponse {
            view_id,
            loaded_count,
            revision,
        })
    }

    /// 读窗口之上的一页（规则见 [`Self::load_newer_timeline`]）。
    pub(super) async fn read_newer_page(
        &self,
        conversation_id: &str,
        newest_seq: u64,
        limit: usize,
    ) -> Result<PageRead> {
        let api = &self.inner.timeline;
        let (_, mut coverage) = api.timeline_paging_state(conversation_id).await?;
        let mut messages: Vec<IMMessage> = Vec::with_capacity(limit);
        let mut fetches = 0;
        loop {
            let top = messages
                .last()
                .map(|message| message.conversation_seq)
                .unwrap_or(newest_seq);
            let highest = coverage.highest_proven_seq();
            let after = match coverage.range_containing(top.saturating_add(1)) {
                Some(range) => {
                    let (rows, more) = api
                        .timeline_rows_after(conversation_id, top, range.to, limit - messages.len())
                        .await?;
                    messages.extend(rows);
                    if !more && range.to >= highest {
                        return self.reach_latest(conversation_id, messages).await;
                    }
                    if messages.len() >= limit {
                        return Ok(PageRead::newer(messages));
                    }
                    range.to
                }
                // 已在最高已证实 seq 处：之上只有头部未证实行。
                None if top >= highest => {
                    return self.reach_latest(conversation_id, messages).await;
                }
                None => top,
            };
            if fetches == MAX_FETCHES_PER_PAGE {
                return Ok(PageRead::newer(messages));
            }
            fetches += 1;
            if let Err(error) = self
                .fetch_after(conversation_id, after, limit - messages.len())
                .await
            {
                return Ok(PageRead::newer(messages).failed(error));
            }
            let (_, extended) = api.timeline_paging_state(conversation_id).await?;
            let progressed = extended.range_containing(after.saturating_add(1)).is_some();
            coverage = extended;
            if !progressed {
                return Ok(PageRead::newer(messages));
            }
        }
    }

    pub(super) async fn reach_latest(
        &self,
        conversation_id: &str,
        messages: Vec<IMMessage>,
    ) -> Result<PageRead> {
        let top = messages
            .iter()
            .map(|message| message.conversation_seq)
            .max()
            .unwrap_or(0);
        let mut page = PageRead::newer(messages);
        page.head = self.head_rows(conversation_id, top).await?;
        page.reached_latest = true;
        Ok(page)
    }

    pub(super) async fn fetch_after(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<()> {
        let Some(sync) = &self.inner.session_sync else {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "未配置同步",
            ));
        };
        sync.request_message_page_after_seq_detached(
            conversation_id,
            after_seq,
            limit.max(1) as i32,
        )
        .await
        .map(|_| ())
    }

    /// 窗口直接换成最新窗口（与不带锚点的打开相同），版本号递增并以快照推出。
    pub(crate) async fn jump_to_latest_timeline(
        &self,
        request: TimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        self.session_guard
            .run(self.jump_to_latest_timeline_inner(request))
            .await
    }

    pub(super) async fn jump_to_latest_timeline_inner(
        &self,
        request: TimelineViewRequest,
    ) -> Result<TimelineViewPageResponse> {
        let view_id = required_view_id(&request.view_id)?;
        let Some((conversation_id, page_size)) = self
            .with_timeline(&view_id, |view| {
                (view.window.conversation_id.clone(), view.page_size)
            })
            .await
        else {
            return Ok(closed_page(view_id));
        };
        self.jump_to_latest_inner(view_id, &conversation_id, page_size)
            .await
    }

    pub(super) async fn jump_to_latest_inner(
        &self,
        view_id: String,
        conversation_id: &str,
        page_size: u32,
    ) -> Result<TimelineViewPageResponse> {
        let latest = self.open_latest_window(conversation_id, page_size).await?;
        let loaded_count = latest.messages.len() as u32;
        let (revision, update) = {
            let mut views = self.inner.views.write().await;
            let Some(registration) = views.timelines.get_mut(&view_id) else {
                return Ok(closed_page(view_id));
            };
            let update = replace_timeline(&view_id, registration, latest);
            (registration.revision, Some(update))
        };
        self.publish(update);
        Ok(TimelineViewPageResponse {
            view_id,
            loaded_count,
            revision,
        })
    }
}
