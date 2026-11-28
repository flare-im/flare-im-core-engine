//! 会话列表、冷启动快照、多会话追赶与单会话同步的运行流程（`SyncProtocolAdapter` 的第二个 impl 块）。

use super::*;

impl SyncProtocolAdapter {
    /// 拉取会话列表（conversation.proto SyncConversationsRequest，经 DATA 发送）
    pub async fn sync_conversations_impl(&self, user_id: &str) -> Result<()> {
        self.sync_conversations_with_context(user_id, SyncRunContext::initial_login())
            .await
    }

    pub async fn sync_conversations_with_context(
        &self,
        user_id: &str,
        run: SyncRunContext,
    ) -> Result<()> {
        tracing::debug!(user_id = %user_id, "开始同步会话列表");

        {
            let mut user = self.active_user_id.lock().await;
            *user = user_id.to_string();
        }
        self.transition_sync(&run, SyncTransition::SyncRequested);
        if run.needs_startup_catch_up()
            && let Err(error) = self.push_local_read_states_before_summary_sync().await
        {
            tracing::warn!(
                error = %error,
                "push local read states before summary sync failed"
            );
        }
        let prior_cursor = self
            .stores
            .cursors
            .get_conversation_cursor(user_id, CONVERSATION_CURSOR_KEY)
            .await?;
        let local_cursor_ms = prior_cursor.as_ref().and_then(|cursor| {
            if cursor.last_seq > 0 {
                Some(cursor.last_seq)
            } else if cursor.synced_at > 0 {
                Some(cursor.synced_at)
            } else {
                None
            }
        });
        let remote_cursor_ms = match self
            .get_remote_cursor_seq(user_id, CONVERSATION_CURSOR_KEY)
            .await
        {
            Ok(cursor) => cursor,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "远端会话游标拉取失败，跳过远端游标继续会话列表同步"
                );
                None
            }
        };

        let local_conv_count = self.stores.conversations.list().await?.len();
        let cursor_selection = SyncPolicy::select_conversation_cursor_ms(
            local_cursor_ms,
            remote_cursor_ms,
            local_conv_count,
        );
        if cursor_selection.drop_local_incremental_cursor {
            tracing::debug!(
                "服务端未返回 __conversations__ 游标（常见于同步编排实例冷启动/缓存未命中）；放弃本地时间游标，全量拉会话列表"
            );
        }
        let mut cursor = cursor_selection
            .selected_cursor_ms
            .map(|value| value.to_string())
            .unwrap_or_default();

        tracing::debug!(
            local_cursor = ?local_cursor_ms,
            remote_cursor = ?remote_cursor_ms,
            using_cursor = %cursor,
            local_conv_count,
            "会话同步游标信息"
        );

        // I6 冷启 bootstrap bundle：无列表游标（真冷启/游标丢失）时，一次 RPC/页 同时拿
        // top-N 摘要 + 每会话首页消息（活跃度降序，首屏先到），替代 列表→逐会话消息 的串行瀑布。
        if cursor.is_empty() {
            return self.cold_start_bundle_sync(user_id, &run).await;
        }

        let mut total_synced = 0usize;
        loop {
            tracing::debug!(
                cursor = %cursor,
                "发送会话同步请求"
            );
            let resp = match self
                .sync_request_use_case
                .request_conversations(cursor.clone(), 100)
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    tracing::error!(error = %error, "会话同步响应接收失败");
                    self.transition_sync(&run, SyncTransition::SyncFailed);
                    return Err(error);
                }
            };

            tracing::debug!(
                conversations_count = resp.conversations.len(),
                has_more = resp.has_more,
                "收到会话同步响应"
            );

            let applied = self
                .sync_apply_use_case
                .apply_conversations(user_id, &ConversationsPage::from(&resp))
                .await?;
            total_synced += resp.conversations.len();
            let server_cursor_ms = snapshot_cursor_watermark_ms(&resp.next_cursor);
            if server_cursor_ms > 0 {
                // 列表水位是伪 key（无本地消息行），必须走无钳制保存。
                self.save_watermark_cursor(user_id, CONVERSATION_CURSOR_KEY, server_cursor_ms)
                    .await?;
            }
            if run.needs_startup_catch_up() {
                self.sync_conversation_messages_bounded(
                    &applied.message_sync_conversation_ids,
                    run.clone(),
                )
                .await?;
            } else {
                for conversation_id in &applied.message_sync_conversation_ids {
                    if let Err(error) = self
                        .sync_conversation_with_context(conversation_id, run.clone())
                        .await
                    {
                        tracing::warn!(
                            conversation_id = %conversation_id,
                            error = %error,
                            "会话摘要已更新，但补拉会话消息失败"
                        );
                        if run.visibility.is_user_visible() {
                            return Err(error);
                        }
                    }
                }
            }
            if !applied.has_more {
                self.transition_sync(&run, SyncTransition::SyncDone);
                tracing::debug!(total_synced, "会话列表同步完成");
                break;
            }
            cursor = resp.next_cursor;
        }
        Ok(())
    }

    /// I6 冷启 bundle：SyncSnapshot 分页循环（活跃度降序）。每页=摘要+首页消息一次到位；
    /// 页内数据落库后才推进各会话游标（I1）；**列表水位仅在整个 bundle 完成后保存**——
    /// 降序分页中途崩溃时下次仍走 bundle（幂等），避免"水位已到顶、旧会话永不拉取"的缺口。
    async fn cold_start_bundle_sync(&self, user_id: &str, run: &SyncRunContext) -> Result<()> {
        // 首屏放行：首页（最活跃 50 会话 + 首页消息）内联拉取并应用后即返回，
        // 余页交给后台续拉——大账号首屏从 O(页数) 个串行 RPC 压到 1 个。
        // 数据纪律不变：每页应用时建立自身消息/关键位点；列表水位只在全部页完成后保存
        //（中断 → 下次启动列表同步全量兜底，宁可多拉不丢）。
        let first = self.request_cold_bundle_page(String::new()).await?;
        let next_cursor =
            (first.has_more && !first.next_cursor.is_empty()).then(|| first.next_cursor.clone());
        let (watermark_ms, total) = self.apply_cold_bundle_page(user_id, run, first).await?;

        let Some(cursor) = next_cursor else {
            return self
                .finish_cold_bundle(user_id, run, watermark_ms, total)
                .await;
        };

        let continuation_available = self
            .self_weak
            .get()
            .and_then(std::sync::Weak::upgrade)
            .filter(|_| {
                !self
                    .cold_bundle_continuation_in_flight
                    .swap(true, std::sync::atomic::Ordering::AcqRel)
            });
        match continuation_available {
            Some(adapter) => {
                let user_id = user_id.to_string();
                let run = run.clone();
                crate::runtime::executor::spawn_background(async move {
                    adapter
                        .continue_cold_bundle(&user_id, &run, cursor, watermark_ms, total)
                        .await;
                    adapter
                        .cold_bundle_continuation_in_flight
                        .store(false, std::sync::atomic::Ordering::Release);
                });
                Ok(())
            }
            // 未 Arc 装配（测试/裸构造）或续拉已在飞：内联拉完，行为与旧实现一致。
            None => {
                let (watermark_ms, total) = self
                    .drain_cold_bundle_pages(user_id, run, cursor, watermark_ms, total)
                    .await?;
                self.finish_cold_bundle(user_id, run, watermark_ms, total)
                    .await
            }
        }
    }

    /// 后台续拉余页（首页已放行首屏）。错误不上抛：告警后放弃本轮，
    /// 列表水位未保存 → 下次启动列表同步全量兜底。
    async fn continue_cold_bundle(
        &self,
        user_id: &str,
        run: &SyncRunContext,
        cursor: String,
        watermark_ms: u64,
        total: usize,
    ) {
        match self
            .drain_cold_bundle_pages(user_id, run, cursor, watermark_ms, total)
            .await
        {
            Ok((watermark_ms, total)) => {
                if let Err(error) = self
                    .finish_cold_bundle(user_id, run, watermark_ms, total)
                    .await
                {
                    tracing::warn!(error = %error, "冷启 bundle 收尾失败（下次启动全量兜底）");
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, "冷启 bundle 后台续拉中断（下次启动全量兜底）");
            }
        }
    }

    /// 页间流水线排空：应用第 N 页的同时并发请求第 N+1 页（网络等待与本地落库重叠；
    /// 服务端 BootstrapPageCache 使续拉页命中快照缓存，预取不放大服务端成本）。
    /// 每页前校验会话未切换（登出/换号即中止，写入幂等）。
    async fn drain_cold_bundle_pages(
        &self,
        user_id: &str,
        run: &SyncRunContext,
        first_cursor: String,
        mut watermark_ms: u64,
        mut total: usize,
    ) -> Result<(u64, usize)> {
        let mut current = self.request_cold_bundle_page(first_cursor).await?;
        loop {
            if self.current_user_id().await != user_id {
                tracing::info!("冷启 bundle 续拉中止：会话已切换");
                return Ok((watermark_ms, total));
            }
            let next_cursor = (current.has_more && !current.next_cursor.is_empty())
                .then(|| current.next_cursor.clone());
            let (applied, fetched) = match next_cursor {
                Some(cursor) => {
                    let (applied, fetched) = futures::join!(
                        self.apply_cold_bundle_page(user_id, run, current),
                        self.request_cold_bundle_page(cursor),
                    );
                    (applied, Some(fetched))
                }
                None => (
                    self.apply_cold_bundle_page(user_id, run, current).await,
                    None,
                ),
            };
            let (page_watermark, page_total) = applied?;
            watermark_ms = watermark_ms.max(page_watermark);
            total += page_total;
            match fetched {
                Some(next) => current = next?,
                None => return Ok((watermark_ms, total)),
            }
        }
    }

    async fn finish_cold_bundle(
        &self,
        user_id: &str,
        run: &SyncRunContext,
        watermark_ms: u64,
        total: usize,
    ) -> Result<()> {
        if watermark_ms > 0 {
            self.save_watermark_cursor(user_id, CONVERSATION_CURSOR_KEY, watermark_ms)
                .await?;
        }
        self.transition_sync(run, SyncTransition::SyncDone);
        tracing::info!(
            total,
            watermark_ms,
            "冷启 bundle 同步完成（摘要+首页消息一次到位）"
        );
        Ok(())
    }

    async fn request_cold_bundle_page(
        &self,
        snapshot_cursor: String,
    ) -> Result<flare_proto::common::SyncSnapshotSyncRes> {
        const COLD_BUNDLE_PAGE_CONVERSATIONS: i32 = 50;
        const COLD_BUNDLE_MESSAGES_PER_CONVERSATION: i32 = 30;
        self.sync_request_use_case
            .request_sync_snapshot(flare_proto::common::SyncSnapshotSync {
                conversation_ids: Vec::new(),
                messages_per_conversation: COLD_BUNDLE_MESSAGES_PER_CONVERSATION,
                include_deleted: false,
                include_conversations: true,
                snapshot_cursor,
                newest_first: true,
                conversation_page_limit: COLD_BUNDLE_PAGE_CONVERSATIONS,
            })
            .await
    }

    /// 应用一页冷启 bundle：摘要 + 首页消息 + 快照双位点。按值消费整页（免逐行深拷贝）。
    /// 返回（页内最大水位, 行数）。
    async fn apply_cold_bundle_page(
        &self,
        user_id: &str,
        run: &SyncRunContext,
        res: flare_proto::common::SyncSnapshotSyncRes,
    ) -> Result<(u64, usize)> {
        // WASM 上 yield_for_frame 是 setTimeout(0) 宏任务（嵌套 >5 层被钳到 ~4ms），
        // 逐行让帧一页 50 行最多白等 ~200ms；按块让帧兼顾流畅与冷启速度。
        const YIELD_EVERY_ROWS: usize = 8;
        if !res.conversations.is_empty() {
            self.transition_sync(run, SyncTransition::DataReceived);
        }

        let mut rows = res.conversations;
        let summaries: Vec<_> = rows
            .iter_mut()
            .filter_map(|row| row.summary.take())
            .collect();
        if !summaries.is_empty() {
            let synthesized = flare_proto::common::ConversationsSyncRes {
                conversations: summaries,
                next_cursor: String::new(),
                has_more: false,
                hints: None,
            };
            self.sync_apply_use_case
                .apply_conversations(user_id, &ConversationsPage::from(&synthesized))
                .await?;
        }
        let mut watermark_ms: u64 = 0;
        let mut total = 0usize;
        // 页内先落数据、页末一批建双位点（I1 仍守"先数据后游标"，只是更晚）：
        // 每行 2 次串行 upsert（消息游标+关键位点）→ 每页 1 个事务。
        let mut cursor_entries: Vec<(String, u64)> = Vec::with_capacity(rows.len() * 2);
        let mut remote_pushes: Vec<(String, u64)> = Vec::with_capacity(rows.len());
        for row in rows {
            total += 1;
            watermark_ms = watermark_ms.max(row.last_message_at.max(0) as u64);
            let conversation_id = row.conversation_id.clone();
            let last_seq = self
                .sync_apply_use_case
                .apply_snapshot_row(user_id, SnapshotRow::from(row))
                .await?;
            if last_seq > 0 {
                cursor_entries.push((conversation_id.clone(), last_seq));
                cursor_entries.push((critical_event_cursor_key(&conversation_id), last_seq));
                remote_pushes.push((conversation_id, last_seq));
            }
            if total.is_multiple_of(YIELD_EVERY_ROWS) {
                crate::runtime::executor::yield_for_frame().await;
            }
        }
        self.sync_apply_use_case
            .save_watermarks(user_id, &cursor_entries)
            .await?;
        for (conversation_id, last_seq) in remote_pushes {
            // 去抖合并队列（K4），页末统一入队。
            self.queue_remote_cursor(&conversation_id, last_seq).await?;
        }
        Ok((watermark_ms, total))
    }

    /// I7：批量起始位点——3 次批量读替代每会话 3 次串行往返（批量优于 N+1；
    /// WASM/IndexedDB 桥上尤其显著，呼应 timeline-open N+1 教训）。
    async fn multi_conversation_start_positions(
        &self,
        user_id: &str,
        conversation_ids: &[String],
    ) -> Result<HashMap<String, u64>> {
        let cursors = self
            .stores
            .cursors
            .get_conversation_cursors(user_id, conversation_ids)
            .await?;
        let cleared_floors: HashMap<String, u64> = self
            .stores
            .conversations
            .get_many(conversation_ids)
            .await?
            .into_iter()
            .map(|c| {
                let floor = crate::domain::sync_visibility_floor(&c);
                (c.conversation_id, floor)
            })
            .collect();
        let local_max_seqs = self
            .stores
            .conversations
            .get_local_max_seqs(conversation_ids)
            .await?;

        let mut positions = HashMap::with_capacity(conversation_ids.len());
        for conversation_id in conversation_ids {
            let cursor_last_seq = cursors
                .get(conversation_id)
                .map(|cursor| cursor.last_seq)
                .unwrap_or(0);
            let cleared_floor = cleared_floors.get(conversation_id).copied().unwrap_or(0);
            let local_max_seq = local_max_seqs.get(conversation_id).copied().unwrap_or(0);
            positions.insert(
                conversation_id.clone(),
                local_message_sync_start_seq(cursor_last_seq, local_max_seq, cleared_floor),
            );
        }
        Ok(positions)
    }

    /// 批量补齐多个会话消息：一次 `MultiConversationSync` 请求承载多个 changed conversation，
    /// 每个 slice 仍复用单会话 page 应用逻辑，保留现有 LWW、pending 合并、缺口游标推进语义。
    pub(crate) async fn sync_multi_conversations_with_context(
        &self,
        conversation_ids: &[String],
        run: SyncRunContext,
        limit_per_conversation: i32,
    ) -> Result<MultiConversationCatchUpReport> {
        let mut seen = HashSet::new();
        let mut active: Vec<String> = conversation_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .filter_map(|id| {
                if seen.insert(id.to_string()) {
                    Some(id.to_string())
                } else {
                    None
                }
            })
            .collect();
        if active.is_empty() {
            return Ok(MultiConversationCatchUpReport::default());
        }

        self.transition_sync(&run, SyncTransition::SyncRequested);
        let user_id = self.current_user_id().await;
        let mut positions = self
            .multi_conversation_start_positions(&user_id, &active)
            .await?;
        let page_limit = limit_per_conversation.max(1);
        let mut report = MultiConversationCatchUpReport {
            requested_conversations: active.len(),
            ..Default::default()
        };
        let mut applied_conversation_ids = HashSet::new();

        while !active.is_empty() {
            report.pages = report.pages.saturating_add(1);
            tracing::debug!(
                conversations = active.len(),
                page = report.pages,
                limit_per_conversation = page_limit,
                "请求批量会话消息同步页面"
            );
            let active_positions = active
                .iter()
                .filter_map(|id| positions.get(id).map(|seq| (id.clone(), *seq)))
                .collect::<HashMap<_, _>>();
            let resp = self
                .sync_request_use_case
                .request_multi_conversation(active.clone(), active_positions, page_limit)
                .await?;
            let Some(SyncResPayload::MultiConversation(multi)) = resp.payload else {
                self.transition_sync(&run, SyncTransition::SyncFailed);
                return Err(CoreSdkError::general_error(
                    "unexpected multi conversation sync response".to_string(),
                ));
            };

            let mut returned = HashSet::new();
            let mut next_active = Vec::new();
            let has_more_pages = multi.has_more;
            for slice in multi.slices {
                if slice.conversation_id.trim().is_empty() {
                    continue;
                }
                let conversation_id = slice.conversation_id.clone();
                returned.insert(conversation_id.clone());
                let requested_after_seq =
                    positions.get(&conversation_id).copied().unwrap_or_default();
                let single = single_response_from_multi_slice(slice);
                report.decoded_items = report.decoded_items.saturating_add(single.items.len());
                let single_resp = SyncRes {
                    payload: Some(SyncResPayload::SingleConversation(single)),
                };
                match self
                    .apply_sync_res_single(
                        &run,
                        &conversation_id,
                        &single_resp,
                        requested_after_seq,
                        // 批量切片走服务端 contiguous 构造（缺口补 tombstone），
                        // 不会是 tail 快照；空游标即可。
                        "",
                    )
                    .await
                {
                    Ok((next_seq, has_more, _next_cursor)) => {
                        applied_conversation_ids.insert(conversation_id.clone());
                        report.applied_conversations = applied_conversation_ids.len();
                        if has_more {
                            if next_seq > requested_after_seq {
                                positions.insert(conversation_id.clone(), next_seq);
                                next_active.push(conversation_id);
                            } else {
                                report.failed_conversations =
                                    report.failed_conversations.saturating_add(1);
                                tracing::warn!(
                                    conversation_id = %conversation_id,
                                    requested_after_seq,
                                    next_seq,
                                    "批量消息同步未推进，等待后续缺口修复"
                                );
                            }
                        }
                    }
                    Err(error) => {
                        report.failed_conversations = report.failed_conversations.saturating_add(1);
                        tracing::warn!(
                            conversation_id = %conversation_id,
                            error = %error,
                            "批量消息 slice 应用失败"
                        );
                    }
                }
            }

            for conversation_id in &active {
                if !returned.contains(conversation_id) {
                    report.failed_conversations = report.failed_conversations.saturating_add(1);
                    tracing::warn!(
                        conversation_id = %conversation_id,
                        "批量消息同步响应缺少会话 slice"
                    );
                }
            }
            // I9：每应用完一页 slices 让帧，catch-up 中不饿死渲染/事件循环（WASM 尤其）。
            crate::runtime::executor::yield_for_frame().await;

            if !has_more_pages || next_active.is_empty() {
                break;
            }
            active = next_active;
        }

        Ok(report)
    }

    async fn sync_conversation_messages_bounded(
        &self,
        conversation_ids: &[String],
        run: SyncRunContext,
    ) -> Result<()> {
        if conversation_ids.is_empty() {
            return Ok(());
        }
        let report = self
            .sync_multi_conversations_with_context(
                conversation_ids,
                run.clone(),
                DEFAULT_SYNC_LIMIT,
            )
            .await?;
        tracing::debug!(
            requested = report.requested_conversations,
            applied = report.applied_conversations,
            failed = report.failed_conversations,
            pages = report.pages,
            decoded_items = report.decoded_items,
            "会话摘要更新后的批量消息补拉完成"
        );
        Ok(())
    }

    /// 单会话消息同步（sync.proto Sync.single_conversation，经 DATA 发送）
    pub async fn sync_conversation(&self, conversation_id: &str) -> Result<()> {
        self.sync_conversation_with_context(
            conversation_id,
            SyncRunContext::manual_single_conversation(),
        )
        .await
    }

    #[tracing::instrument(skip(self, run), fields(conversation_id = %conversation_id, trigger = ?run.trigger))]
    pub async fn sync_conversation_with_context(
        &self,
        conversation_id: &str,
        run: SyncRunContext,
    ) -> Result<()> {
        tracing::debug!(conversation_id = %conversation_id, "开始同步会话消息");
        let started_at = now_millis();

        self.transition_sync(&run, SyncTransition::SyncRequested);
        let user_id = self.current_user_id().await;
        let cursor_last_seq = self
            .stores
            .cursors
            .get_conversation_cursor(&user_id, conversation_id)
            .await?
            .map(|c| c.last_seq)
            .unwrap_or(0);
        let conversation = self.stores.conversations.get(conversation_id).await?;
        let cleared_floor = conversation
            .as_ref()
            .map(crate::domain::sync_visibility_floor)
            .unwrap_or(0);
        let local_max_seq = self
            .stores
            .conversations
            .get_local_max_seq(conversation_id)
            .await?;
        let remote_cursor_seq = if user_id.is_empty() {
            0
        } else {
            self.get_remote_cursor_seq(&user_id, conversation_id)
                .await
                .ok()
                .flatten()
                .unwrap_or(0)
        };
        let last_seq = local_message_sync_start_seq(cursor_last_seq, local_max_seq, cleared_floor);

        tracing::debug!(
            conversation_id = %conversation_id,
            user_id = %user_id,
            last_seq = last_seq,
            cursor_last_seq = cursor_last_seq,
            local_max_seq = local_max_seq,
            cleared_floor = cleared_floor,
            remote_cursor_seq = remote_cursor_seq,
            "会话消息同步起始位置"
        );

        let (page_count, total_messages) = self
            .sync_conversation_loop(&run, conversation_id, last_seq, DEFAULT_SYNC_LIMIT)
            .await?;
        tracing::debug!(
            conversation_id = %conversation_id,
            total_pages = page_count,
            total_messages = total_messages,
            "会话消息同步完成"
        );
        self.metrics.histogram_with_labels(
            "sync.conversation_duration_ms",
            &[MetricLabel::new("trigger", format!("{:?}", run.trigger))],
            now_millis().saturating_sub(started_at) as f64,
        );
        self.metrics
            .counter("sync.messages_total", total_messages as u64);
        self.metrics
            .gauge("sync.last_finished_at_ms", now_millis() as i64);
        // 会话级关键事件兜底回放容易在会话数较多时放大 QueryEvents 请求量，
        // 且与全局 key_events 任务存在重复。这里不阻塞消息同步链路，优先保证消息实时性。
        Ok(())
    }

    /// 按需同步非单聊会话成员。会话列表只负责摘要；成员在打开会话、发起群通话或空闲任务中调用。
    pub async fn sync_conversation_participants(
        &self,
        conversation_id: &str,
        page_limit: i32,
    ) -> Result<Vec<crate::domain::ConversationParticipant>> {
        let Some(store) = &self.stores.conversation_participants else {
            return Ok(Vec::new());
        };
        let known_version = store.version(conversation_id).await?;
        let mut cursor = String::new();
        let mut all = Vec::new();
        let mut first_page = true;
        loop {
            let resp = self
                .sync_request_use_case
                .request_conversation_participants(ConversationParticipantsSync {
                    conversation_id: conversation_id.to_string(),
                    known_participant_version: known_version,
                    cursor: cursor.clone(),
                    limit: page_limit.max(1),
                    include_removed: false,
                })
                .await?;
            let Some(SyncResPayload::ConversationParticipants(page)) = resp.payload else {
                return Err(CoreSdkError::general_error(
                    "unexpected conversation participants response".to_string(),
                ));
            };
            let participants = page
                .participants
                .into_iter()
                .map(crate::domain::ConversationParticipant::from)
                .collect::<Vec<_>>();
            if !participants.is_empty() || first_page {
                store
                    .save_page(
                        conversation_id,
                        &participants,
                        page.participant_version,
                        first_page && cursor.is_empty(),
                    )
                    .await?;
            }
            all.extend(participants);
            if !page.has_more {
                break;
            }
            cursor = page.next_cursor;
            first_page = false;
        }
        Ok(all)
    }

    /// 单会话消息同步（显式指定 last_seq 与 limit，供业务层对接 storage sync 契约）
    pub async fn sync_conversation_from_seq(
        &self,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
    ) -> Result<()> {
        self.sync_conversation_from_seq_with_context(
            conversation_id,
            last_seq,
            limit,
            SyncRunContext::silent_gap_repair(),
        )
        .await
    }

    pub async fn sync_conversation_backfill_before_seq(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: i32,
    ) -> Result<bool> {
        if before_seq == 0 {
            return Ok(false);
        }
        let run = SyncRunContext::silent_gap_repair();
        self.transition_sync(&run, SyncTransition::SyncRequested);
        let page_limit = if limit > 0 { limit } else { DEFAULT_SYNC_LIMIT };
        let resp = self
            .sync_request_use_case
            .request_backfill_page(conversation_id, before_seq, page_limit)
            .await?;
        let Some(SyncResPayload::SingleConversation(sc)) = resp.payload else {
            self.transition_sync(&run, SyncTransition::SyncDone);
            return Ok(false);
        };
        let has_more = sc.has_more;
        let page = SyncPage::from(&sc);
        let user_id = self.current_user_id().await;
        let applied = self
            .sync_apply_use_case
            .apply_single_conversation_page(
                conversation_id,
                &user_id,
                0,
                &page,
                InboundDelivery::HistoryReplay,
            )
            .await?;
        if applied.has_decoded_items {
            self.transition_sync(&run, SyncTransition::DataReceived);
        }
        // 落库之后才写它证明的区间：还有更早则 [页内最小 seq, before - 1]，否则 [1, before - 1]。
        self.sync_apply_use_case
            .record_backfill_coverage(conversation_id, before_seq, &page)
            .await;
        self.transition_sync(&run, SyncTransition::SyncDone);
        Ok(has_more)
    }

    /// 取 `after_seq` 之后的一页：消息落库、写入它证明的区间，**不推进同步游标**。
    ///
    /// 围绕某条消息打开时间线时向新的方向取页用它：那一页可能远在游标之下，推进游标会把它
    /// 挪到孤岛上，之后的实时消息和缺口补拉都会错位。返回（页内连续到的 seq, 服务端是否还有更新的）。
    pub async fn sync_conversation_page_after_seq_detached(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: i32,
    ) -> Result<(u64, bool)> {
        let run = SyncRunContext::detached_page();
        self.transition_sync(&run, SyncTransition::SyncRequested);
        let page_limit = if limit > 0 { limit } else { DEFAULT_SYNC_LIMIT };
        let (max_seq, has_more, _next_cursor) = self
            .request_single_page(&run, conversation_id, after_seq, page_limit, String::new())
            .await?;
        Ok((max_seq, has_more))
    }

    pub async fn sync_conversation_from_seq_with_context(
        &self,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
        run: SyncRunContext,
    ) -> Result<()> {
        self.transition_sync(&run, SyncTransition::SyncRequested);
        let page_limit = if limit > 0 { limit } else { DEFAULT_SYNC_LIMIT };
        let _ = self
            .sync_conversation_loop(&run, conversation_id, last_seq, page_limit)
            .await?;
        Ok(())
    }

    async fn sync_conversation_loop(
        &self,
        run: &SyncRunContext,
        conversation_id: &str,
        start_seq: u64,
        page_limit: i32,
    ) -> Result<(usize, usize)> {
        let mut from_seq = start_seq;
        let mut cursor = String::new();
        let mut total_messages = 0usize;
        let mut page_count = 0usize;

        loop {
            page_count += 1;
            let (next_seq, has_more, next_cursor) = self
                .request_single_page(run, conversation_id, from_seq, page_limit, cursor)
                .await?;

            let messages_in_page = if next_seq > from_seq {
                (next_seq - from_seq) as usize
            } else {
                0
            };
            total_messages += messages_in_page;

            tracing::debug!(
                conversation_id = %conversation_id,
                page = page_count,
                from_seq = from_seq,
                next_seq = next_seq,
                has_more = has_more,
                messages_in_page = messages_in_page,
                total_messages = total_messages,
                "消息同步页面完成"
            );

            if next_seq <= from_seq {
                if should_repair_operation_only_gap(start_seq, from_seq, next_seq) {
                    tracing::debug!(
                        conversation_id = %conversation_id,
                        start_seq,
                        from_seq,
                        next_seq,
                        "消息增量未推进，执行 operation-only 窗口修复"
                    );
                    let _ = self
                        .request_single_page(run, conversation_id, 0, page_limit, String::new())
                        .await?;
                }
                if has_more {
                    tracing::warn!(
                        conversation_id = %conversation_id,
                        from_seq,
                        next_seq,
                        "消息同步页面未推进但仍存在远端水位，停止本轮同步并等待后续补偿"
                    );
                    self.transition_sync(run, SyncTransition::SyncFailed);
                }
                break;
            }
            if !has_more {
                break;
            }
            from_seq = next_seq;
            cursor = next_cursor;
        }

        Ok((page_count, total_messages))
    }
}

pub(super) fn should_repair_operation_only_gap(
    start_seq: u64,
    from_seq: u64,
    next_seq: u64,
) -> bool {
    start_seq > 0 && from_seq >= start_seq && next_seq <= from_seq
}

/// 冷启 tail 页识别：`after_seq=0 且无游标` 时服务端回的是**快照**语义 ——
/// 只有最新一段消息 + 服务端水位，旧史留给按需回溯。这种页从 0 起算连续性恒为 0，
/// 当增量页处理会让游标永远推不动：每轮同步拉回同一页，实时消息也进不了时间线。
///
/// 判据必须同时成立，才不会把「真的从 seq 1 开始、只是本地还没落库」的增量页误判成快照：
/// 页里确实解出了东西（不是空页），但连续位点仍是 0（说明服务端跳过了头部），
/// 且服务端给出了非零水位。
pub(super) fn is_cold_start_tail_snapshot(
    requested_after_seq: u64,
    cursor: &str,
    has_decoded_items: bool,
    safe_max_seq: u64,
    remote_max_seq: u64,
) -> bool {
    requested_after_seq == 0
        && cursor.trim().is_empty()
        && has_decoded_items
        && safe_max_seq == 0
        && remote_max_seq > 0
}
