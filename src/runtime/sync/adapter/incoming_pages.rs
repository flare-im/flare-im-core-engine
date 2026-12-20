use super::*;
use crate::application::commands::sync::apply::models::AppliedSingleConversationPage;

impl SyncProtocolAdapter {
    /// Apply a decoded message page and advance the cursor when the run permits it.
    pub(super) async fn apply_single_page(
        &self,
        run: &SyncRunContext,
        conversation_id: &str,
        reply: Option<SyncPageReply>,
        requested_after_seq: u64,
        requested_cursor: &str,
    ) -> Result<(u64, bool, String)> {
        let Some(SyncPageReply {
            page,
            snapshot_required,
        }) = reply
        else {
            tracing::warn!(conversation_id = %conversation_id, "同步响应payload为空或类型不匹配");
            self.transition_sync(run, SyncTransition::SyncDone);
            return Ok((0, false, String::new()));
        };

        tracing::debug!(
            conversation_id = %conversation_id,
            items_count = page.entries.len(),
            max_seq = page.max_conversation_seq,
            has_more = page.has_more,
            "收到消息同步响应"
        );

        // I2：服务端明示增量窗口已失效 → 放弃本页增量回放，切快照重建（游标置服务端水位）。
        // 不推进游标的页不做重建：重建会把游标挪到服务端水位。
        if run.advances_cursor && snapshot_required {
            tracing::warn!(
                conversation_id = %conversation_id,
                "服务端建议快照重建，切换 gap-too-large 快照路径"
            );
            let cutover_seq = self
                .resync_conversation_from_snapshot(conversation_id)
                .await?;
            self.transition_sync(run, SyncTransition::SyncDone);
            return Ok((cutover_seq, false, String::new()));
        }

        let user_id = self.current_user_id().await;
        let (cursor_seq, cleared_floor) = self.local_page_bounds(&user_id, conversation_id).await?;
        // 不推进游标的页从请求位点起算：它可能在游标之上，也可能远在游标之下。
        let decode_after_seq = if run.advances_cursor {
            cursor_seq.min(requested_after_seq)
        } else {
            requested_after_seq
        }
        .max(cleared_floor);

        tracing::debug!(
            conversation_id = %conversation_id,
            cursor_seq = cursor_seq,
            requested_after_seq = requested_after_seq,
            cleared_floor = cleared_floor,
            decode_after_seq = decode_after_seq,
            "本地已知消息seq"
        );

        let applied = self
            .sync_apply_use_case
            .apply_single_conversation_page(
                conversation_id,
                &user_id,
                decode_after_seq,
                &page,
                page_delivery(run),
            )
            .await?;
        if applied.has_decoded_items {
            self.transition_sync(run, SyncTransition::DataReceived);
        }
        // 冷启 tail 页是快照语义（最新一段 + 服务端水位，旧史按需回溯）：
        // 按增量页要求「从 0 连续」永远不成立，游标会卡死在 0，实时消息也进不了时间线。
        if !applied.has_unapplied_entries
            && is_cold_start_tail_snapshot(
                requested_after_seq,
                requested_cursor,
                applied.has_decoded_items,
                applied.max_seq,
                applied.remote_max_seq,
            )
        {
            tracing::info!(
                conversation_id = %conversation_id,
                remote_max_seq = applied.remote_max_seq,
                item_count = page.entries.len(),
                "冷启 tail 页按快照采信：游标推到服务端水位，旧史留给按需回溯"
            );
            self.commit_tail_page(run, conversation_id, &user_id, &applied, page.has_more)
                .await?;
            return Ok((applied.remote_max_seq, false, String::new()));
        }

        if applied.has_seq_gap {
            tracing::warn!(
                conversation_id = %conversation_id,
                cursor_seq,
                requested_after_seq,
                decode_after_seq,
                safe_max_seq = applied.max_seq,
                remote_max_seq = applied.remote_max_seq,
                "消息同步未到达远端水位，保留 cursor 在连续位点并等待后续补偿"
            );
        }
        self.finish_incremental_page(
            run,
            conversation_id,
            &user_id,
            cursor_seq.max(cleared_floor),
            &applied,
        )
        .await?;
        Ok((applied.max_seq, applied.has_more, applied.next_cursor))
    }

    async fn local_page_bounds(&self, user_id: &str, conversation_id: &str) -> Result<(u64, u64)> {
        let cursor_seq = if user_id.is_empty() {
            0
        } else {
            self.stores
                .cursors
                .get_conversation_cursor(user_id, conversation_id)
                .await?
                .map(|c| c.last_seq)
                .unwrap_or(0)
        };
        let tombstone_floor = crate::application::ConversationLocalLifecycle::read_tombstone(
            self.stores.cursors.as_ref(),
            conversation_id,
        )
        .await?
        .map_or(0, |tombstone| tombstone.deleted_through_seq);
        let cleared_floor = self
            .stores
            .conversations
            .get(conversation_id)
            .await?
            .map(|c| crate::domain::sync_visibility_floor(&c))
            .unwrap_or(0)
            .max(tombstone_floor);
        Ok((cursor_seq, cleared_floor))
    }

    async fn commit_tail_page(
        &self,
        run: &SyncRunContext,
        conversation_id: &str,
        user_id: &str,
        applied: &AppliedSingleConversationPage,
        page_has_more: bool,
    ) -> Result<()> {
        // 尾页证明从页内最小 seq 到水位，不从 1 起：更旧的历史留给往旧翻页时回填。
        self.sync_apply_use_case
            .record_coverage(
                conversation_id,
                crate::domain::timeline::tail_page_range(
                    applied.min_item_seq,
                    applied.remote_max_seq.max(applied.max_item_seq),
                ),
            )
            .await;
        if !user_id.is_empty() && run.advances_cursor {
            self.save_watermark_cursor(user_id, conversation_id, applied.remote_max_seq)
                .await?;
            if !page_has_more && applied.tail_proves_watermark {
                self.sync_apply_use_case
                    .record_timeline_sync(
                        user_id,
                        TimelineSyncScope::Conversation(conversation_id),
                        applied.remote_max_seq,
                    )
                    .await?;
            }
        }
        self.transition_sync(run, SyncTransition::SyncDone);
        Ok(())
    }

    async fn finish_incremental_page(
        &self,
        run: &SyncRunContext,
        conversation_id: &str,
        user_id: &str,
        known_local_seq: u64,
        applied: &AppliedSingleConversationPage,
    ) -> Result<()> {
        let local_version =
            if applied.max_seq > known_local_seq && !user_id.is_empty() && run.advances_cursor {
                self.save_cursor_with_remote(
                    user_id,
                    conversation_id,
                    applied.max_seq,
                    &applied.absent_seqs,
                )
                .await?
            } else {
                known_local_seq
            };
        if applied.has_more {
            self.transition_sync(run, SyncTransition::BatchDone);
        } else {
            if run.advances_cursor && !user_id.is_empty() && local_version >= applied.remote_max_seq
            {
                self.sync_apply_use_case
                    .record_timeline_sync(
                        user_id,
                        TimelineSyncScope::Conversation(conversation_id),
                        local_version,
                    )
                    .await?;
            }
            self.transition_sync(run, SyncTransition::SyncDone);
        }
        Ok(())
    }

    pub(super) async fn request_single_page(
        &self,
        run: &SyncRunContext,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
        cursor: String,
    ) -> Result<(u64, bool, String)> {
        tracing::debug!(
            conversation_id = %conversation_id,
            last_seq = last_seq,
            limit = limit,
            cursor = %cursor,
            "请求消息同步页面"
        );
        let response = request_sync_page_with_retry(conversation_id, || {
            self.sync_socket
                .request_single_page(conversation_id, last_seq, limit, cursor.clone())
        })
        .await;
        match response {
            Ok(response) => {
                self.apply_single_page(run, conversation_id, response, last_seq, &cursor)
                    .await
            }
            Err(error) => {
                self.transition_sync(run, SyncTransition::SyncFailed);
                Err(error)
            }
        }
    }

    /// 关键事件回放补偿。`conversations` 由调用方提供（sync phase 内传共享快照，×N list 查询→×1）。
    pub async fn sync_critical_events(
        &self,
        conversations: &[crate::domain::Conversation],
        reason: SyncReason,
    ) -> Result<()> {
        if reason == SyncReason::WarmStartupCalibration {
            let recent = SyncPolicy::recently_active_conversations(conversations);
            return self
                .replay_critical_events(recent.into_iter(), reason)
                .await;
        }
        self.replay_critical_events(conversations.iter(), reason)
            .await
    }

    async fn replay_critical_events<'a>(
        &self,
        conversations: impl ExactSizeIterator<Item = &'a crate::domain::Conversation>,
        reason: SyncReason,
    ) -> Result<()> {
        let user_id = self.current_user_id().await;
        if user_id.is_empty() || conversations.len() == 0 {
            return Ok(());
        }

        let total = conversations.len();
        let mut skipped = 0usize;
        for conversation in conversations {
            let summary_max_seq = conversation.max_seq;
            let conversation_id = conversation.conversation_id.clone();
            if conversation_id.trim().is_empty() {
                continue;
            }
            let cursor_key = critical_event_cursor_key(&conversation_id);
            let mut after_seq = self
                .stores
                .cursors
                .get_conversation_cursor(&user_id, &cursor_key)
                .await?
                .map(|c| c.last_seq)
                .unwrap_or(0);

            if !SyncPolicy::should_query_critical_events(conversation, after_seq, reason) {
                skipped = skipped.saturating_add(1);
                continue;
            }
            let mut fully_caught_up = false;

            loop {
                let resp = match self
                    .sync_socket
                    .request_query_events(
                        &conversation_id,
                        after_seq,
                        200,
                        SyncPolicy::critical_event_query_plan().event_types,
                    )
                    .await
                {
                    Ok(resp) => resp,
                    Err(e) => {
                        tracing::warn!(
                            conversation_id = %conversation_id,
                            error = %e,
                            after_seq,
                            "关键事件回放请求失败，跳过该会话本轮后台补偿"
                        );
                        break;
                    }
                };
                let Some(page) = resp else {
                    break;
                };
                // I2：事件流缺口不可回放（服务端返回 stale/resync 建议）→ 快照重建该会话，
                // 事件游标跳到快照水位（快照已物化事件最终态，≤水位的事件被快照覆盖）。
                if page.snapshot_required {
                    // 快照切换在 resync 内一并建立消息游标 + 关键事件位点（双位点同源）。
                    if let Err(e) = self
                        .resync_conversation_from_snapshot(&conversation_id)
                        .await
                    {
                        tracing::warn!(
                            conversation_id = %conversation_id,
                            error = %e,
                            "关键事件缺口快照切换失败，保留游标下轮重试"
                        );
                    }
                    break;
                }
                let applied_event_seqs = self
                    .sync_apply_use_case
                    .apply_critical_events(&user_id, &page.events)
                    .await;
                let safe_event_seq =
                    max_applied_event_prefix_seq(after_seq, &page.events, &applied_event_seqs);
                if safe_event_seq > after_seq {
                    after_seq = safe_event_seq;
                    self.save_critical_checkpoint(&user_id, &cursor_key, safe_event_seq)
                        .await;
                }
                if page.max_conversation_seq > safe_event_seq {
                    tracing::warn!(
                        conversation_id = %conversation_id,
                        after_seq,
                        safe_event_seq,
                        remote_max_seq = page.max_conversation_seq,
                        "关键事件回放未连续完成，保留 cursor 等待后续重放"
                    );
                    break;
                }
                if !page.has_more || page.max_conversation_seq == 0 {
                    fully_caught_up = true;
                    break;
                }
            }

            // 完整回放后才允许后续高频检查按摘要跳过。保留高于消息序号的事件位点。
            if fully_caught_up && summary_max_seq > after_seq {
                self.save_critical_checkpoint(&user_id, &cursor_key, summary_max_seq)
                    .await;
            }
        }
        tracing::debug!(total, skipped, ?reason, "critical events sweep done");
        Ok(())
    }
}

/// 补拉的一页怎么交付：只有首次登录（新装、换账号、清了数据）拉的是历史；热启动（含后台被平台拉起）、
/// 重连等补的是断线期间的消息，没人提醒过的照常提醒。
pub(super) fn page_delivery(run: &SyncRunContext) -> InboundDelivery {
    if run.reason == SyncReason::Startup {
        InboundDelivery::HistoryReplay
    } else {
        InboundDelivery::CatchUp
    }
}
