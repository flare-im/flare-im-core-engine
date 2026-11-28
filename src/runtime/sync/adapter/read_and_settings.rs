use super::*;

impl SyncProtocolAdapter {
    /// 已读上报（ack.proto Ack.payload.read = ReadAck）。
    pub async fn send_read_ack(&self, conversation_id: &str, read_seq: u64) -> Result<()> {
        self.send_read_ack_impl(conversation_id, read_seq).await
    }

    /// 已读位点批量上报（登录前强推与后台 read_states 任务共用；**恒 delta**，I4）：
    /// 只上报"本地已读位点 > 上次已上报位点"的会话，O(会话数)→O(前进数)。
    /// 普通位点按已发送水位去重。显式离线已读一直重发，直到权威读位确认。
    pub async fn push_local_read_states(
        &self,
        conversations: &[crate::domain::Conversation],
    ) -> Result<usize> {
        // 一次批量读全部已上报位点（逐会话 get_raw 在重连/热启是 N 次点查）。
        // 批量失败 → 空表 → 全部视为前进（保守重推，不欠推）。
        let ack_keys: Vec<String> = conversations
            .iter()
            .map(|conversation| Self::read_ack_cursor_key(&conversation.conversation_id))
            .collect();
        let acked = self
            .stores
            .cursors
            .get_raws(&ack_keys)
            .await
            .unwrap_or_default();

        let mut ack_count = 0usize;
        let mut skipped = 0usize;
        for (conversation, ack_key) in conversations.iter().zip(&ack_keys) {
            let pending = crate::domain::pending_read_seq(conversation);
            let Some(read_seq) =
                pending.or_else(|| ReadPosition::from_conversation(conversation).ack_read_seq())
            else {
                continue;
            };
            let advanced = acked
                .get(ack_key)
                .and_then(|raw| raw.parse::<u64>().ok())
                .map(|last| read_seq > last)
                // 未知/解析失败视为前进 → 上报（保守）。
                .unwrap_or(true);
            if pending.is_none() && !advanced {
                skipped = skipped.saturating_add(1);
                continue;
            }
            self.send_read_ack_impl(&conversation.conversation_id, read_seq)
                .await?;
            self.remember_read_ack(&conversation.conversation_id, read_seq)
                .await;
            ack_count = ack_count.saturating_add(1);
        }
        if ack_count > 0 || skipped > 0 {
            tracing::debug!(ack_count, skipped, "pushed local read states to server");
        }
        Ok(ack_count)
    }

    pub(super) fn read_ack_cursor_key(conversation_id: &str) -> String {
        format!("read_ack:{conversation_id}")
    }

    pub(super) async fn remember_read_ack(&self, conversation_id: &str, read_seq: u64) {
        let key = Self::read_ack_cursor_key(conversation_id);
        if let Err(error) = self
            .stores
            .cursors
            .save_raw(&key, &read_seq.to_string())
            .await
        {
            tracing::warn!(conversation_id, error = %error, "记录已读上报位点失败，下次将重复上报");
        }
    }

    /// 冷启动/重连拉摘要前，先把本地**前进过的**已读位点推给服务端（delta），
    /// 使 participants 表读位与客户端一致、摘要 `last_read_seq` 不依赖反推。
    /// 冷启本地为空=天然 no-op；重连未前进=零 ack（I4 重连轻量化）。
    pub(super) async fn push_local_read_states_before_summary_sync(&self) -> Result<usize> {
        let list = self.stores.conversations.list().await?;
        self.push_local_read_states(&list).await
    }

    pub(super) async fn send_read_ack_impl(
        &self,
        conversation_id: &str,
        read_seq: u64,
    ) -> Result<()> {
        let ack = build_read_ack(
            self.sync_request_use_case.device_id(),
            conversation_id,
            read_seq,
        );
        self.sender.send_ack(&ack).await
    }

    /// 显式建群：把整张成员表一次性交服务端建群（之后消息不再携带成员表）。返回服务端是否建群成功；
    /// 失败（返回 false 或网络错误）时调用方回退到"首条消息携带成员表"的兜底建群。
    pub async fn ensure_conversation(
        &self,
        conversation_id: &str,
        conversation_type: i32,
        business_type: &str,
        channel_id: &str,
        member_ids: Vec<String>,
    ) -> Result<bool> {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversation_id is required",
            ));
        }
        let resp = self
            .sync_request_use_case
            .request_ensure_conversation(EnsureConversationSync {
                conversation_id: conversation_id.to_string(),
                conversation_type,
                business_type: business_type.to_string(),
                channel_id: channel_id.to_string(),
                member_ids,
            })
            .await?;
        match resp.payload {
            Some(SyncResPayload::EnsureConversation(res)) => Ok(res.ok),
            _ => Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "unexpected ensure conversation sync response",
            )),
        }
    }

    /// 上行同步当前用户的会话偏好（置顶/免打扰/归档/草稿/大群全部消息通知）。
    pub async fn push_conversation_user_settings(
        &self,
        conversation_id: &str,
        base_settings_version: u64,
        patch: ConversationUserSettingsPatch,
    ) -> Result<()> {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversation_id is required",
            ));
        }
        let resp = self
            .sync_request_use_case
            .request_conversation_user_settings(ConversationUserSettingsSync {
                conversation_id: conversation_id.to_string(),
                is_pinned: patch.is_pinned,
                is_muted: patch.is_muted,
                is_archived: patch.is_archived,
                draft: patch.draft,
                base_settings_version,
                clear_history_through_seq: patch.clear_history_through_seq,
                notify_all: patch.notify_all,
            })
            .await?;
        let Some(SyncResPayload::ConversationUserSettings(res)) = resp.payload else {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "unexpected conversation user settings sync response",
            ));
        };
        let Some(settings) = res.settings else {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "conversation user settings sync response missing settings",
            ));
        };
        if patch.clear_history_through_seq.is_some()
            && settings.history_cleared_through_seq.is_none()
        {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                "server did not confirm the conversation history cutoff",
            ));
        }
        if let Some(mut conversation) = self.stores.conversations.get(conversation_id).await? {
            if let Some(cutoff) = settings.history_cleared_through_seq {
                let confirmed_floor =
                    crate::domain::local_cleared_through_seq(&conversation.ext).max(cutoff);
                crate::domain::set_local_cleared_through_seq(
                    &mut conversation.ext,
                    confirmed_floor,
                );
                conversation.visible_after_seq =
                    conversation.visible_after_seq.max(confirmed_floor);
                if cutoff > 0 && conversation.max_seq <= cutoff {
                    conversation.last_message_id = None;
                    conversation.last_sender_id = None;
                    conversation.last_message_at = None;
                    conversation.last_message_preview = None;
                    conversation.last_message = None;
                    conversation.unread_count = 0;
                }
                conversation.last_read_seq = conversation.last_read_seq.max(cutoff);
            }
            conversation.is_pinned = settings.is_pinned;
            conversation.is_muted = settings.is_muted;
            conversation.is_mention_only = Some(settings.is_mention_only);
            conversation.is_archived = settings.is_archived;
            conversation.draft = non_empty(&settings.draft);
            set_notify_all(&mut conversation, settings.notify_all);
            apply_remote_settings_version(&mut conversation, settings.settings_version);
            self.stores
                .conversations
                .save_batch(&[conversation])
                .await?;
        }
        Ok(())
    }

    pub async fn push_conversation_user_settings_from_local(
        &self,
        conversation_id: &str,
        base_settings_version: u64,
        conversation: &crate::domain::Conversation,
    ) -> Result<()> {
        self.push_conversation_user_settings(
            conversation_id,
            base_settings_version,
            ConversationUserSettingsPatch {
                is_pinned: Some(conversation.is_pinned),
                is_muted: Some(conversation.is_muted),
                is_archived: Some(conversation.is_archived),
                draft: conversation.draft.clone(),
                notify_all: crate::domain::conversation::model::user_settings::notify_all_in(
                    &conversation.ext,
                ),
                ..Default::default()
            },
        )
        .await
    }
}
