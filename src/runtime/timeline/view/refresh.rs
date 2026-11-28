//! 打开中视图的刷新：订阅事件、按计划重读窗口与会话列表、推出增量。

use crate::runtime::timeline::view::*;

impl ViewEngine {
    pub(super) fn spawn_refresh_worker(&self) -> BackgroundTask {
        let inner = Arc::downgrade(&self.inner);
        let bus = self.inner.bus.clone();
        // 先订阅再起任务：构造之后、任务第一次运行之前写入的名字也不会漏掉。
        let name_changes = bus.subscribe_name_changes();
        spawn_background_task(async move {
            let mut rx = bus.subscribe_raw();
            loop {
                let mut plan = tokio::select! {
                    event = rx.recv() => match event {
                        Ok(event) => {
                            let Some(plan) = view_refresh_plan(&event) else {
                                continue;
                            };
                            plan
                        }
                        Err(_) => break,
                    },
                    change = name_changes.recv() => ViewRefreshPlan::names(change),
                };
                delay(VIEW_REFRESH_DEBOUNCE).await;

                let mut closed = false;
                loop {
                    match rx.try_recv() {
                        Ok(event) => {
                            if let Some(next_plan) = view_refresh_plan(&event) {
                                plan.merge(next_plan);
                            }
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            closed = true;
                            break;
                        }
                    }
                }
                if let Some(change) = name_changes.try_recv() {
                    plan.names.merge(change);
                }

                let Some(inner) = inner.upgrade() else {
                    break;
                };
                let api = ViewEngine {
                    inner,
                    session_guard: crate::runtime::session::guard::SessionGuard::disabled(
                        "view worker",
                    ),
                };
                if bus
                    .lifetime()
                    .until_retired(api.refresh_open_views(plan))
                    .await
                    .is_none()
                {
                    break;
                }
                if closed {
                    break;
                }
            }
        })
    }

    /// 事件驱动的刷新，按实时合并规则：
    ///
    /// | 窗口 | 新消息 | 其他消息事件 | 同步完成 / 需要重同步 |
    /// | --- | --- | --- | --- |
    /// | 接在最新 | 有序追加，超上限从旧的一端裁掉 | 只按 id 重读涉及的行，`upsert` 或 `remove` | 在窗口的 seq 范围内重读 |
    /// | 脱离最新 | 不追加，只更新已在窗口里的行 | 同上 | 同上 |
    ///
    /// 在脱离最新的会话里发送消息时先回到最新，待发送行随最新窗口一起推出。事件不带消息 id 时
    /// 退化为在窗口的 seq 范围内重读。会话事件只换会话摘要，可见下限升高（清空记录）时换成最新窗口。
    ///
    /// 名字投影的输入变了（身份缓存的资料名与别名、会话内成员昵称）：时间线只按 id 重读窗口里
    /// 这些人发出的行（成员昵称只看所在会话），会话摘要以他们命名时一并换；会话列表只重读以他们
    /// 命名的会话。本轮已经在窗口范围内重读、或会整体重读列表的，不再重读一遍。
    pub(super) async fn refresh_open_views(&self, plan: ViewRefreshPlan) {
        if !plan.live.is_empty() {
            self.refresh_live(&plan.live).await;
        }
        if !plan.rows.is_empty() {
            self.refresh_rows(&plan.rows).await;
        }
        if let Some(target) = &plan.reread {
            self.reread_windows(target).await;
        }
        if let Some(target) = &plan.headers {
            self.refresh_headers(target, plan.reread.as_ref()).await;
        }
        if !plan.names.is_empty() {
            self.refresh_timeline_names(&plan.names, plan.reread.as_ref(), plan.headers.as_ref())
                .await;
            if !plan.refresh_conversation_lists {
                self.refresh_conversation_list_names(&plan.names).await;
            }
        }
        if plan.refresh_conversation_lists {
            self.refresh_conversation_lists().await;
        }
    }

    /// 打开的时间线视图：视图 id、会话 id，以及读这一刻的窗口状态。
    pub(super) async fn timeline_views<T>(
        &self,
        mut select: impl FnMut(&str, &TimelineViewRegistration) -> Option<T>,
    ) -> Vec<(String, T)> {
        let views = self.inner.views.read().await;
        views
            .timelines
            .iter()
            .filter_map(|(view_id, view)| {
                select(view_id, view).map(|value| (view_id.clone(), value))
            })
            .collect()
    }

    pub(super) async fn refresh_live(&self, messages: &[IMMessage]) {
        let mut by_conversation: HashMap<String, Vec<IMMessage>> = HashMap::new();
        for message in messages {
            let conversation_id = message.conversation_id.trim();
            if !conversation_id.is_empty() {
                by_conversation
                    .entry(conversation_id.to_string())
                    .or_default()
                    .push(message.clone());
            }
        }
        // 脱离最新的视图里出现了本机刚发出的待发送行，或接在最新的视图还没有已发送的行：
        // 换成最新窗口（待发送行已先落库，随最新窗口一起推出）。其余视图做有序合并。
        let targets = self
            .timeline_views(|_, view| {
                let incoming = by_conversation.get(&view.window.conversation_id)?;
                let own_send = incoming.iter().any(is_local_pending_send);
                let reset = (!view.window.attached_to_latest && own_send)
                    || (view.window.attached_to_latest && view.window.oldest_seq().is_none());
                Some((
                    view.window.conversation_id.clone(),
                    view.page_size,
                    reset,
                    view.cached_open,
                ))
            })
            .await;
        if targets.is_empty() {
            return;
        }

        let mut hydrated: HashMap<String, (Vec<IMMessage>, Option<Conversation>)> = HashMap::new();
        for (view_id, (conversation_id, page_size, reset, cached_open)) in targets {
            if cached_open {
                self.reread_windows(&ViewRefreshTarget::conversation(&conversation_id))
                    .await;
                continue;
            }
            if reset {
                match self.latest_window(&conversation_id, page_size).await {
                    Ok(latest) => self.replace_window(&view_id, latest).await,
                    Err(error) => warn_refresh(&view_id, &error),
                }
                continue;
            }
            if !hydrated.contains_key(&conversation_id) {
                let mut rows = by_conversation
                    .get(&conversation_id)
                    .cloned()
                    .unwrap_or_default();
                if let Err(error) = self
                    .inner
                    .timeline
                    .hydrate_timeline_messages(&mut rows)
                    .await
                {
                    warn_refresh(&view_id, &error);
                    continue;
                }
                let header = self
                    .inner
                    .timeline
                    .get(&conversation_id)
                    .await
                    .unwrap_or_default();
                hydrated.insert(conversation_id.clone(), (rows, header));
            }
            let Some((rows, header)) = hydrated.get(&conversation_id) else {
                continue;
            };
            let touched = rows.iter().map(IMMessage::row_key).collect::<HashSet<_>>();
            let update = {
                let mut views = self.inner.views.write().await;
                let Some(registration) = views.timelines.get_mut(&view_id) else {
                    continue;
                };
                let mut next = registration.window.clone();
                merge_live(&mut next, rows);
                if header.is_some() {
                    next.conversation = header.clone();
                }
                next.trim_older_end(MAX_TIMELINE_WINDOW_MESSAGES);
                commit_timeline(&view_id, registration, next, CompareRows::Keys(&touched))
            };
            self.publish(update);
        }
    }

    /// 按 id 只重读事件涉及、且在窗口里的那几行。不在窗口里的 id 不读。
    pub(super) async fn refresh_rows(&self, ids: &[MessageRef]) {
        let targets = self
            .timeline_views(|_, view| {
                let rows = view
                    .window
                    .messages
                    .iter()
                    .filter(|message| {
                        ids.iter().any(|reference| {
                            reference
                                .conversation_id
                                .as_deref()
                                .is_none_or(|id| id == view.window.conversation_id)
                                && reference.matches(message)
                        })
                    })
                    .map(WindowRow::of)
                    .collect::<Vec<_>>();
                (!rows.is_empty()).then(|| (rows, visibility_floor(&view.window)))
            })
            .await;
        for (view_id, (rows, floor)) in targets {
            let (keys, fresh) = match self.reread_rows(&rows).await {
                Ok(read) => read,
                Err(error) => {
                    warn_refresh(&view_id, &error);
                    continue;
                }
            };
            let update = {
                let mut views = self.inner.views.write().await;
                let Some(registration) = views.timelines.get_mut(&view_id) else {
                    continue;
                };
                let mut next = registration.window.clone();
                apply_reread_rows(&mut next, &keys, &fresh, floor);
                commit_timeline(&view_id, registration, next, CompareRows::Keys(&keys))
            };
            self.publish(update);
        }
    }

    /// 按 id 重读窗口里的这几行：有客户端 id 的按客户端 id 读（行键就是它），其余按服务端 id 读，
    /// 各一次批量查询。返回这几行的行键与读到的行（读不到的行已删除或不再可见）。
    pub(super) async fn reread_rows(
        &self,
        rows: &[WindowRow],
    ) -> Result<(HashSet<String>, Vec<IMMessage>)> {
        let mut client_ids = Vec::new();
        let mut server_ids = Vec::new();
        for row in rows {
            if !row.client_msg_id.is_empty() {
                client_ids.push(row.client_msg_id.clone());
            } else {
                server_ids.push(row.server_id.clone());
            }
        }
        let fresh = self
            .inner
            .timeline
            .timeline_rows_by_id(&client_ids, &server_ids)
            .await?;
        Ok((rows.iter().map(|row| row.key.clone()).collect(), fresh))
    }

    /// 名字变了的人：每个打开的时间线只按 id 重读窗口里他们发出的行（成员昵称只看所在会话），
    /// 会话摘要以他们命名时（[`shows_renamed_people`]）一并重读摘要，一次提交、版本号加 1；重新
    /// 投影后内容没变的行不推。本轮已在窗口范围内重读的视图（同步完成等）跳过，已换过摘要的不再读摘要。
    pub(super) async fn refresh_timeline_names(
        &self,
        change: &NameChange,
        reread: Option<&ViewRefreshTarget>,
        headers: Option<&ViewRefreshTarget>,
    ) {
        let targets = self
            .timeline_views(|_, view| {
                let conversation_id = view.window.conversation_id.as_str();
                if reread.is_some_and(|target| target.matches_timeline(conversation_id)) {
                    return None;
                }
                let rows = view
                    .window
                    .messages
                    .iter()
                    .filter(|message| change.renames_sender(conversation_id, message.sender_id()))
                    .map(WindowRow::of)
                    .collect::<Vec<_>>();
                let header = !headers
                    .is_some_and(|target| target.matches_timeline(conversation_id))
                    && view
                        .window
                        .conversation
                        .as_ref()
                        .is_some_and(|conversation| shows_renamed_people(change, conversation));
                (!rows.is_empty() || header).then(|| {
                    (
                        conversation_id.to_string(),
                        rows,
                        header,
                        visibility_floor(&view.window),
                    )
                })
            })
            .await;
        for (view_id, (conversation_id, rows, header, floor)) in targets {
            let (keys, fresh) = if rows.is_empty() {
                (HashSet::new(), Vec::new())
            } else {
                match self.reread_rows(&rows).await {
                    Ok(read) => read,
                    Err(error) => {
                        warn_refresh(&view_id, &error);
                        continue;
                    }
                }
            };
            let conversation = if header {
                match self.inner.timeline.get(&conversation_id).await {
                    Ok(conversation) => conversation,
                    Err(error) => {
                        warn_refresh(&view_id, &error);
                        None
                    }
                }
            } else {
                None
            };
            let update = {
                let mut views = self.inner.views.write().await;
                let Some(registration) = views.timelines.get_mut(&view_id) else {
                    continue;
                };
                let mut next = registration.window.clone();
                if !keys.is_empty() {
                    apply_reread_rows(&mut next, &keys, &fresh, floor);
                }
                if conversation.is_some() {
                    next.conversation = conversation;
                }
                commit_timeline(&view_id, registration, next, CompareRows::Keys(&keys))
            };
            self.publish(update);
        }
    }

    /// 名字变了的人：每个打开的会话列表只重读以他们命名的会话（[`shows_renamed_people`]），原位
    /// 换掉，内容变了的推 `update`，版本号加 1。列表里没有受影响的会话时什么也不读。
    pub(super) async fn refresh_conversation_list_names(&self, change: &NameChange) {
        let targets = {
            let views = self.inner.views.read().await;
            views
                .conversation_lists
                .iter()
                .filter_map(|(view_id, view)| {
                    let ids = view
                        .last_snapshot
                        .conversations
                        .iter()
                        .filter(|conversation| shows_renamed_people(change, conversation))
                        .map(|conversation| conversation.conversation_id.clone())
                        .collect::<Vec<_>>();
                    (!ids.is_empty()).then(|| (view_id.clone(), ids))
                })
                .collect::<Vec<_>>()
        };
        if targets.is_empty() {
            return;
        }
        let mut ids = targets
            .iter()
            .flat_map(|(_, ids)| ids.iter().cloned())
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        let fresh = match self.inner.timeline.get_multiple(&ids).await {
            Ok(fresh) => fresh
                .into_iter()
                .map(|conversation| (conversation.conversation_id.clone(), conversation))
                .collect::<HashMap<_, _>>(),
            Err(error) => {
                tracing::warn!(
                    target = "flare_sdk.view",
                    error = %error,
                    "refresh conversation list names failed"
                );
                return;
            }
        };
        for (view_id, ids) in targets {
            let update = {
                let mut views = self.inner.views.write().await;
                let Some(registration) = views.conversation_lists.get_mut(&view_id) else {
                    continue;
                };
                let mut next = registration.last_snapshot.clone();
                for conversation in next.conversations.iter_mut() {
                    if ids.contains(&conversation.conversation_id)
                        && let Some(fresh) = fresh.get(&conversation.conversation_id)
                    {
                        *conversation = fresh.clone();
                    }
                }
                let update = conversation_list_view_update(
                    &view_id,
                    registration.revision + 1,
                    &registration.last_snapshot,
                    &next,
                );
                if update.is_some() {
                    registration.revision += 1;
                }
                registration.last_snapshot = next;
                update
            };
            self.publish(update);
        }
    }

    /// 在窗口的 seq 范围内重读：接在最新时读窗口最旧一行之上的全部行（含头部未证实行与
    /// 待发送行），脱离最新时只读窗口两端之间。`hasOlder` 由区间与窗口之下的本地行回答，
    /// 所以重读不会让它回跳。
    pub(super) async fn reread_windows(&self, target: &ViewRefreshTarget) {
        let targets = self
            .timeline_views(|_, view| {
                target
                    .matches_timeline(&view.window.conversation_id)
                    .then(|| {
                        (
                            view.window.conversation_id.clone(),
                            view.page_size,
                            view.window.attached_to_latest,
                            view.cached_open,
                            view.window.oldest_seq(),
                            view.window.newest_seq(),
                        )
                    })
            })
            .await;
        for (view_id, (conversation_id, page_size, attached, cached_open, oldest, newest)) in
            targets
        {
            let mut pending = None;
            if cached_open && let Ok(latest) = self.latest_window(&conversation_id, page_size).await
            {
                if latest.oldest_seq().is_some() || !latest.has_older {
                    let update = {
                        let mut views = self.inner.views.write().await;
                        views.timelines.get_mut(&view_id).and_then(|view| {
                            if !view.cached_open {
                                return None;
                            }
                            commit_timeline(&view_id, view, latest, CompareRows::All)
                        })
                    };
                    self.publish(update);
                    continue;
                }
                pending = Some(latest.messages);
            }
            let (Some(oldest), Some(newest)) = (oldest, newest) else {
                if attached {
                    match self.latest_window(&conversation_id, page_size).await {
                        Ok(latest) => self.commit_window(&view_id, latest, None).await,
                        Err(error) => warn_refresh(&view_id, &error),
                    }
                }
                continue;
            };
            let reread = if attached {
                self.inner
                    .timeline
                    .reload_timeline_window(&conversation_id, oldest, MAX_TIMELINE_WINDOW_MESSAGES)
                    .await
                    .map(|snapshot| (snapshot.conversation, snapshot.messages, snapshot.has_more))
            } else {
                self.reread_detached(&conversation_id, oldest, newest).await
            };
            match reread {
                Ok((conversation, mut messages, has_older)) => {
                    if let Some(pending) = pending {
                        messages.extend(pending);
                    }
                    let window = TimelineWindow {
                        conversation_id: conversation_id.clone(),
                        conversation,
                        messages,
                        has_older,
                        attached_to_latest: attached,
                        anchor_key: None,
                    };
                    self.commit_window(
                        &view_id,
                        window,
                        Some((oldest, (!attached).then_some(newest))),
                    )
                    .await
                }
                Err(error) => warn_refresh(&view_id, &error),
            }
        }
    }

    pub(super) async fn reread_detached(
        &self,
        conversation_id: &str,
        oldest: u64,
        newest: u64,
    ) -> Result<(Option<Conversation>, Vec<IMMessage>, bool)> {
        let api = &self.inner.timeline;
        let (conversation, coverage) = api.timeline_paging_state(conversation_id).await?;
        let (messages, _) = api
            .timeline_rows_after(
                conversation_id,
                oldest.saturating_sub(1),
                newest,
                MAX_TIMELINE_WINDOW_MESSAGES,
            )
            .await?;
        let (below, _) = api
            .timeline_rows_in_range(conversation_id, 1, oldest, 1)
            .await?;
        let oldest_now = messages
            .first()
            .map(|message| message.conversation_seq)
            .unwrap_or(oldest);
        Ok((
            conversation,
            messages,
            coverage.has_older(oldest_now, !below.is_empty()),
        ))
    }

    /// 用重读得到的窗口替换当前窗口。`reread_range` 是重读覆盖的 seq 范围（`newest = None`
    /// 表示一直到最新）：重读期间往旧、往新翻页并入的范围外的行保留，hasOlder 随之保留。
    pub(super) async fn commit_window(
        &self,
        view_id: &str,
        mut fresh: TimelineWindow,
        reread_range: Option<(u64, Option<u64>)>,
    ) {
        let update = {
            let mut views = self.inner.views.write().await;
            let Some(registration) = views.timelines.get_mut(view_id) else {
                return;
            };
            let current = &registration.window;
            fresh.anchor_key = current.anchor_key.clone();
            let floor = fresh
                .conversation
                .as_ref()
                .map_or(0, crate::domain::sync_visibility_floor);
            if let Some((from, to)) = reread_range {
                if current.attached_to_latest != fresh.attached_to_latest {
                    // 重读期间窗口换了方向（回到最新）：这份重读已经过时。
                    return;
                }
                let outside = current
                    .messages
                    .iter()
                    .filter(|message| {
                        let seq = message.conversation_seq;
                        seq > floor && seq > 0 && (seq < from || to.is_some_and(|to| seq > to))
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if outside.iter().any(|row| row.conversation_seq < from) {
                    fresh.has_older = current.has_older;
                }
                if !outside.is_empty() {
                    fresh.messages.extend(outside);
                    fresh.messages.sort_by(IMMessage::compare_for_timeline_asc);
                }
            }
            if fresh.attached_to_latest {
                fresh.trim_older_end(MAX_TIMELINE_WINDOW_MESSAGES);
            } else {
                fresh.trim_newer_end(MAX_TIMELINE_WINDOW_MESSAGES);
            }
            commit_timeline(view_id, registration, fresh, CompareRows::All)
        };
        self.publish(update);
    }

    pub(super) async fn replace_window(&self, view_id: &str, latest: TimelineWindow) {
        let update = {
            let mut views = self.inner.views.write().await;
            let Some(registration) = views.timelines.get_mut(view_id) else {
                return;
            };
            replace_timeline(view_id, registration, latest)
        };
        self.publish(Some(update));
    }

    /// 会话摘要变了：只换摘要；可见下限升高（本地清空记录、服务端历史可见起点）时，
    /// 下限之下的行不再可见，换成最新窗口。已在本轮重读过的视图跳过。
    pub(super) async fn refresh_headers(
        &self,
        target: &ViewRefreshTarget,
        reread: Option<&ViewRefreshTarget>,
    ) {
        let targets = self
            .timeline_views(|_, view| {
                let conversation_id = &view.window.conversation_id;
                (target.matches_timeline(conversation_id)
                    && !reread.is_some_and(|reread| reread.matches_timeline(conversation_id)))
                .then(|| (conversation_id.clone(), view.page_size))
            })
            .await;
        for (view_id, (conversation_id, page_size)) in targets {
            let header = match self.inner.timeline.get(&conversation_id).await {
                Ok(header) => header,
                Err(error) => {
                    warn_refresh(&view_id, &error);
                    continue;
                }
            };
            let floor = header
                .as_ref()
                .map(crate::domain::sync_visibility_floor)
                .unwrap_or(0);
            let reset = self
                .with_timeline(&view_id, |view| {
                    let old_floor = view
                        .window
                        .conversation
                        .as_ref()
                        .map(crate::domain::sync_visibility_floor)
                        .unwrap_or(0);
                    floor > old_floor
                        && view.window.messages.iter().any(|message| {
                            message.conversation_seq > 0 && message.conversation_seq <= floor
                        })
                })
                .await
                .unwrap_or(false);
            if reset {
                match self.latest_window(&conversation_id, page_size).await {
                    Ok(latest) => self.replace_window(&view_id, latest).await,
                    Err(error) => warn_refresh(&view_id, &error),
                }
                continue;
            }
            let update = {
                let mut views = self.inner.views.write().await;
                let Some(registration) = views.timelines.get_mut(&view_id) else {
                    continue;
                };
                let mut next = registration.window.clone();
                next.conversation = header;
                commit_timeline(&view_id, registration, next, CompareRows::None)
            };
            self.publish(update);
        }
    }

    pub(super) async fn refresh_conversation_lists(&self) {
        let lists = {
            let views = self.inner.views.read().await;
            views
                .conversation_lists
                .iter()
                .map(|(view_id, view)| (view_id.clone(), view.request.clone()))
                .collect::<Vec<_>>()
        };
        for (view_id, request) in lists {
            match self.conversation_list_snapshot(&request).await {
                Ok(snapshot) => {
                    let update = {
                        let mut views = self.inner.views.write().await;
                        let Some(registration) = views.conversation_lists.get_mut(&view_id) else {
                            continue;
                        };
                        let update = conversation_list_view_update(
                            &view_id,
                            registration.revision + 1,
                            &registration.last_snapshot,
                            &snapshot,
                        );
                        if update.is_some() {
                            registration.revision += 1;
                        }
                        registration.last_snapshot = snapshot;
                        update
                    };
                    self.publish(update);
                }
                Err(error) => tracing::warn!(
                    target = "flare_sdk.view",
                    view_id,
                    error = %error,
                    "refresh conversation list view failed"
                ),
            }
        }
    }
}
