use super::runs::should_repair_operation_only_gap;
use super::*;

impl SyncProtocolAdapter {
    pub(super) async fn sync_conversation_messages_bounded(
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
