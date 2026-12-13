use super::*;

#[async_trait]
impl MessageStore for MemoryMessageStore {
    async fn apply_edit_event(
        &self,
        message_id: &str,
        new_content: Vec<u8>,
        event_seq: Option<u64>,
    ) -> Result<EditApplyResult> {
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, message_id.trim())
        else {
            return Ok(EditApplyResult::NotFound);
        };
        let event_seq = event_seq.filter(|seq| *seq > 0);
        if event_seq.is_some_and(|seq| {
            seq <= message_attribute_seq(&message.attributes, "lastEditEventSeq")
        }) {
            return Ok(EditApplyResult::IgnoredStale);
        }
        Self::update_message_content(message, new_content)?;
        if let Some(seq) = event_seq {
            message
                .attributes
                .insert("lastEditEventSeq".into(), seq.to_string());
        }
        let version =
            message_attribute_seq(&message.attributes, "currentEditVersion").saturating_add(1);
        message
            .attributes
            .insert("currentEditVersion".into(), version.to_string());
        message
            .attributes
            .insert("messageFsmState".into(), "EDITED".into());
        Ok(EditApplyResult::Applied)
    }

    async fn apply_mark_event(
        &self,
        message_id: &str,
        mark_type: i32,
        color: Option<&str>,
        set_mark: bool,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, message_id.trim())
        else {
            return Ok(OperationApplyResult::NotFound);
        };
        if !advance_message_event(&mut message.attributes, "lastMarkEventSeq", event_seq) {
            return Ok(OperationApplyResult::IgnoredStale);
        }
        write_message_mark(&mut message.attributes, mark_type, color, set_mark);
        Ok(OperationApplyResult::Applied)
    }

    async fn set_message_mark(
        &self,
        message_id: &str,
        mark_type: i32,
        color: Option<&str>,
    ) -> Result<()> {
        self.apply_mark_event(message_id, mark_type, color, true, None)
            .await?;
        Ok(())
    }

    async fn clear_message_mark(&self, message_id: &str, mark_type: i32) -> Result<()> {
        self.apply_mark_event(message_id, mark_type, None, false, None)
            .await?;
        Ok(())
    }

    async fn apply_retention_scheduled_event(
        &self,
        message_id: &str,
        policy: &MessageRetentionPolicy,
        state: &MessageRetentionState,
        scheduled_at: i64,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, message_id.trim())
        else {
            return Ok(OperationApplyResult::NotFound);
        };
        let applied = apply_retention_event(
            message,
            RetentionEventKind::Scheduled,
            Some(policy),
            state,
            scheduled_at,
            event_seq,
        );
        self.clear_retained_preview(message).await;
        Ok(applied)
    }

    async fn apply_retention_expired_event(
        &self,
        message_id: &str,
        state: &MessageRetentionState,
        expired_at: i64,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, message_id.trim())
        else {
            return Ok(OperationApplyResult::NotFound);
        };
        let applied = apply_retention_event(
            message,
            RetentionEventKind::Expired,
            None,
            state,
            expired_at,
            event_seq,
        );
        self.clear_retained_preview(message).await;
        Ok(applied)
    }

    async fn apply_retention_purged_event(
        &self,
        message_id: &str,
        state: &MessageRetentionState,
        purged_at: i64,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, message_id.trim())
        else {
            return Ok(OperationApplyResult::NotFound);
        };
        let applied = apply_retention_event(
            message,
            RetentionEventKind::Purged,
            None,
            state,
            purged_at,
            event_seq,
        );
        self.clear_retained_preview(message).await;
        Ok(applied)
    }

    async fn mark_outgoing_read_upto_seq(
        &self,
        conversation_id: &str,
        sender_user_id: &str,
        read_seq: u64,
    ) -> Result<()> {
        let mut data = self.data.write().await;
        data.for_each_in_conversation_mut(conversation_id.trim(), |message| {
            mark_outgoing_message_read(message, conversation_id, sender_user_id, read_seq);
        });
        Ok(())
    }

    async fn reconcile_outgoing_read_by_peer_seq(
        &self,
        conversation_id: &str,
        sender_user_id: &str,
        peer_read_seq: u64,
    ) -> Result<()> {
        let conversation_id = conversation_id.trim();
        let sender_user_id = sender_user_id.trim();
        if conversation_id.is_empty() || sender_user_id.is_empty() {
            return Ok(());
        }
        // 读态单调:对端已读回执只前进（peer_read_seq 单调增），一旦某条被对方读过就恒为已读。
        // 早先这里会对 seq>peer_read_seq 的消息 is_read=false 回退——冷启/陈旧同步下发的偏低
        // （甚至 0）peer_read_seq 会把已读消息退回未读，表现为「双勾过一下变单勾」。
        // 只前进不回退：由 mark_outgoing_read_upto_seq 推进已读，不再 un-read。
        if peer_read_seq > 0 {
            self.mark_outgoing_read_upto_seq(conversation_id, sender_user_id, peer_read_seq)
                .await?;
        }
        Ok(())
    }

    async fn apply_reaction(
        &self,
        conversation_id: &str,
        message_server_id: &str,
        user_id: &str,
        emoji: &str,
        action: i32,
    ) -> Result<()> {
        self.apply_reaction_event(
            conversation_id,
            message_server_id,
            user_id,
            emoji,
            action,
            None,
        )
        .await?;
        Ok(())
    }

    async fn apply_reaction_event(
        &self,
        conversation_id: &str,
        message_server_id: &str,
        user_id: &str,
        emoji: &str,
        action: i32,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let (user_id, emoji) = (user_id.trim(), emoji.trim());
        if user_id.is_empty()
            || emoji.is_empty()
            || !matches!(
                flare_im_core_protocol::common::ReactionAction::try_from(action).ok(),
                Some(
                    flare_im_core_protocol::common::ReactionAction::Add
                        | flare_im_core_protocol::common::ReactionAction::Remove
                )
            )
        {
            return Ok(OperationApplyResult::NotFound);
        }
        let mut data = self.data.write().await;
        let Some(message) =
            Self::get_mut_by_server_or_local_id(&mut data, message_server_id.trim())
        else {
            return Ok(OperationApplyResult::NotFound);
        };
        if message.conversation_id != conversation_id {
            return Ok(OperationApplyResult::NotFound);
        }
        if !advance_message_event(
            &mut message.attributes,
            &format!("lastReactionEventSeq:{user_id}:{emoji}"),
            event_seq,
        ) {
            return Ok(OperationApplyResult::IgnoredStale);
        }
        message.apply_reaction_change(user_id, emoji, action);
        Ok(OperationApplyResult::Applied)
    }

    async fn list_reactions(
        &self,
        message_server_ids: &[String],
    ) -> Result<HashMap<String, Vec<ReactionEntry>>> {
        let data = self.data.read().await;
        let mut out = HashMap::new();
        for id in message_server_ids {
            let target = id.trim();
            if target.is_empty() || out.contains_key(target) {
                continue;
            }
            let message = data.get(target).or_else(|| {
                let mut matches = data
                    .client_rows(target)
                    .map(|(_, row)| row)
                    .filter(|message| message.local_state.is_local);
                let first = matches.next()?;
                matches.next().is_none().then_some(first)
            });
            let Some(message) = message else {
                continue;
            };
            if message.reactions.is_empty() {
                continue;
            }
            out.insert(target.to_owned(), message.reactions.clone());
        }
        Ok(out)
    }

    async fn set_message_flag(
        &self,
        message_id: &str,
        flag_key: &str,
        enabled: bool,
    ) -> Result<()> {
        let target = message_id.trim();
        let key = flag_key.trim();
        if target.is_empty() || key.is_empty() {
            return Ok(());
        }
        let value = if enabled { "true" } else { "false" }.to_string();
        let mut data = self.data.write().await;
        if let Some(message) = Self::get_mut_by_any_message_id(&mut data, target) {
            message.attributes.insert(key.to_string(), value);
        }
        Ok(())
    }

    async fn apply_pin_event(
        &self,
        message_id: &str,
        enabled: bool,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let target = message_id.trim();
        if target.is_empty() {
            return Ok(OperationApplyResult::NotFound);
        }
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, target) else {
            return Ok(OperationApplyResult::NotFound);
        };
        if let Some(seq) = event_seq {
            let current_seq = message_attribute_seq(&message.attributes, "lastPinEventSeq");
            if seq < current_seq {
                return Ok(OperationApplyResult::IgnoredStale);
            }
            message
                .attributes
                .insert("lastPinEventSeq".to_string(), seq.to_string());
        }
        message.attributes.insert(
            "pinned".to_string(),
            if enabled { "true" } else { "false" }.to_string(),
        );
        Ok(OperationApplyResult::Applied)
    }

    async fn apply_plugin_message_state(
        &self,
        message_id: &str,
        state: &PluginMessageState,
    ) -> Result<OperationApplyResult> {
        let values_json = encode_plugin_message_state(state)?;
        let target = message_id.trim();
        if target.is_empty() {
            return Ok(OperationApplyResult::NotFound);
        }
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_any_message_id(&mut data, target) else {
            return Ok(OperationApplyResult::NotFound);
        };
        Ok(
            if write_plugin_message_state(&mut message.attributes, state, &values_json) {
                OperationApplyResult::Applied
            } else {
                OperationApplyResult::IgnoredStale
            },
        )
    }

    async fn apply_plugin_shared_state(
        &self,
        message_id: &str,
        state: &SharedState,
    ) -> Result<OperationApplyResult> {
        validate_plugin_shared_state(state)?;
        let target = message_id.trim();
        if target.is_empty() {
            return Ok(OperationApplyResult::NotFound);
        }
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_any_message_id(&mut data, target) else {
            return Ok(OperationApplyResult::NotFound);
        };
        Ok(
            match write_plugin_shared_state(&mut message.attributes, state) {
                SharedStateOrder::Newer => OperationApplyResult::Applied,
                SharedStateOrder::Same | SharedStateOrder::Older => {
                    OperationApplyResult::IgnoredStale
                }
            },
        )
    }

    async fn update_text_preview(
        &self,
        message_id: &str,
        preview: &str,
    ) -> Result<OperationApplyResult> {
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_any_message_id(&mut data, message_id.trim()) else {
            return Ok(OperationApplyResult::NotFound);
        };
        if message.text_preview == preview {
            return Ok(OperationApplyResult::IgnoredStale);
        }
        message.text_preview = preview.to_owned();
        Ok(OperationApplyResult::Applied)
    }
}
