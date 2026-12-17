use super::*;

#[async_trait]
impl MessageReader for PersistingMessageStore {
    async fn get(&self, message_id: &str) -> Result<Option<IMMessage>> {
        if loads_messages_on_demand(&self.account) {
            let _write = self.reserve_write().await?;
            if let Some(message) = self.inner.get(message_id).await? {
                return Ok(Some(message));
            }
            self.restore_id(message_id).await?;
            return self.finish_read(self.inner.get(message_id).await).await;
        }
        self.inner.get(message_id).await
    }

    async fn get_by_message_key(
        &self,
        key: &flare_im_core_engine::model::MessageKey,
    ) -> Result<Option<IMMessage>> {
        let _write = self.reserve_write().await?;
        self.restore_id(&key.client_msg_id).await?;
        self.finish_read(self.inner.get_by_message_key(key).await)
            .await
    }

    async fn get_by_client_msg_id(&self, client_msg_id: &str) -> Result<Option<IMMessage>> {
        let _write = self.reserve_write().await?;
        self.restore_id(client_msg_id).await?;
        self.finish_read(self.inner.get_by_client_msg_id(client_msg_id).await)
            .await
    }

    async fn get_by_message_ids(&self, message_ids: &[String]) -> Result<Vec<IMMessage>> {
        let _write = self.reserve_write().await?;
        if loads_messages_on_demand(&self.account) {
            self.restore_ids(self.inner.missing_message_ids(message_ids).await)
                .await?;
        }
        self.finish_read(self.inner.get_by_message_ids(message_ids).await)
            .await
    }

    async fn get_by_client_msg_ids(&self, client_msg_ids: &[String]) -> Result<Vec<IMMessage>> {
        let _write = self.reserve_write().await?;
        if loads_messages_on_demand(&self.account) {
            self.restore_ids(client_msg_ids.to_vec()).await?;
        }
        self.finish_read(self.inner.get_by_client_msg_ids(client_msg_ids).await)
            .await
    }

    async fn get_by_conversation(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let _write = self.reserve_write().await?;
        let before = (before_seq > 0 && before_seq < i64::MAX as u64).then_some(before_seq);
        self.restore_window(conversation_id, before, None, Some(limit), None)
            .await?;
        self.finish_read(
            self.inner
                .get_by_conversation(conversation_id, before_seq, limit)
                .await,
        )
        .await
    }

    async fn get_by_conversation_after(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let _write = self.reserve_write().await?;
        self.restore_window(conversation_id, None, Some(after_seq), Some(limit), None)
            .await?;
        self.finish_read(
            self.inner
                .get_by_conversation_after(conversation_id, after_seq, limit)
                .await,
        )
        .await
    }

    async fn get_latest_window_through(
        &self,
        conversation_id: &str,
        oldest_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        if !loads_messages_on_demand(&self.account) {
            return self.get_by_conversation(conversation_id, 0, limit).await;
        }
        let _write = self.reserve_write().await?;
        self.restore_window(conversation_id, None, None, Some(limit), Some(oldest_seq))
            .await?;
        let mut rows = self
            .finish_read(
                self.inner
                    .get_by_conversation(conversation_id, 0, limit)
                    .await,
            )
            .await?;
        if let Some(below) = rows
            .iter()
            .position(|row| row.conversation_seq > 0 && row.conversation_seq < oldest_seq)
        {
            rows.truncate(below + 1);
        }
        Ok(rows)
    }

    async fn get_local_unsent(&self, conversation_id: &str) -> Result<Vec<IMMessage>> {
        let _write = self.reserve_write().await?;
        // A read without bounds restores every row without a seq; one confirmed row is its least.
        self.restore_window(conversation_id, None, None, Some(1), None)
            .await?;
        self.finish_read(self.inner.get_local_unsent(conversation_id).await)
            .await
    }

    async fn oldest_conversation_seq(&self, conversation_id: &str) -> Result<Option<u64>> {
        Ok(self
            .get_by_conversation_after(conversation_id, 0, 1)
            .await?
            .first()
            .map(|row| row.conversation_seq))
    }

    async fn search_by_query(
        &self,
        query: &flare_im_core_engine::model::MessageSearchQuery,
    ) -> Result<Vec<IMMessage>> {
        self.search_stored_messages(query).await
    }

    async fn search(&self, keyword: &str, limit: u32) -> Result<Vec<IMMessage>> {
        self.search_by_query(&flare_im_core_engine::model::MessageSearchQuery::text(
            keyword, limit,
        ))
        .await
    }

    async fn search_in_conversation(
        &self,
        conversation_id: &str,
        keyword: &str,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.search_by_query(
            &flare_im_core_engine::model::MessageSearchQuery::in_conversation(
                conversation_id,
                keyword,
                limit,
            ),
        )
        .await
    }
}

#[async_trait]
impl MessageWriter for PersistingMessageStore {
    async fn save_batch(&self, messages: &[IMMessage]) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let ownership = self.reserve_write().await?;
        if loads_messages_on_demand(&self.account) {
            self.restore_ids(
                messages
                    .iter()
                    .flat_map(|message| [message.server_id.clone(), message.client_msg_id.clone()])
                    .collect(),
            )
            .await?;
        }
        self.inner.save_batch(messages).await?;
        let mut rows = Vec::with_capacity(messages.len());
        let mut previews = HashMap::new();
        for message in messages {
            let lookup_id = if message.server_id.trim().is_empty() {
                message.client_msg_id.trim()
            } else {
                message.server_id.trim()
            };
            let persisted = self
                .get_by_any_message_id(lookup_id)
                .await?
                .unwrap_or_else(|| message.clone());
            if let Some(conversation) = self.retention_preview(&persisted).await? {
                previews.insert(persisted.conversation_id.clone(), conversation);
            }
            rows.push(persisted);
        }
        let conversations = self.conversations.clone();
        let account = self.account.clone();
        let cache = self.inner.clone();
        await_storage_write(
            async move {
                let ids: Vec<_> = rows
                    .iter()
                    .map(|message| message.server_id.clone())
                    .collect();
                let staged = batch_previews(&rows);
                if let Some(committed) = persist_messages(&account, rows, staged).await? {
                    conversations.install_staged_previews(committed).await;
                } else {
                    for conversation in previews.into_values() {
                        persist_conversation(&account, &conversation).await?;
                    }
                }
                prune_message_cache(&account, cache.as_ref(), &ids).await;
                Ok(())
            },
            Some(ownership),
        )
        .await
    }

    async fn save_one(&self, message: &IMMessage) -> Result<()> {
        MessageWriter::save_batch(self, std::slice::from_ref(message)).await
    }

    async fn update_status(
        &self,
        message_id: &str,
        status: flare_im_core_engine::model::MessageStatus,
    ) -> Result<u64> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let affected = self.inner.update_status(message_id, status).await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(affected)
    }

    async fn update_content(&self, message_id: &str, new_content: Vec<u8>) -> Result<bool> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let updated = self.inner.update_content(message_id, new_content).await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(updated)
    }

    async fn delete(&self, message_id: &str) -> Result<()> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let Some(message) = self
            .get_by_any_message_id(message_id)
            .await?
            .filter(|message| message.server_id == message_id || message.local_state.is_local)
        else {
            return Ok(());
        };
        let account = self.account.clone();
        let message_id = latest_message_id(&message);
        let inner = self.inner.clone();
        await_storage_write(
            async move {
                delete_message(&account, &message_id).await?;
                inner.delete(&message_id).await
            },
            Some(ownership),
        )
        .await?;
        Ok(())
    }

    async fn rewrite_conversation_id(
        &self,
        from_conversation_id: &str,
        to_conversation_id: &str,
    ) -> Result<u64> {
        let ownership = self.reserve_write().await?;
        let from = from_conversation_id.trim();
        let to = to_conversation_id.trim();
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(0);
        }
        self.restore_window(from, None, None, None, None).await?;
        let moved = self.inner.rewrite_conversation_id(from, to).await?;
        // Include rows moved by an earlier attempt whose host write failed.
        let moved_messages = self.inner.get_by_conversation(to, 0, u32::MAX).await?;
        for message in moved_messages {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(moved)
    }

    async fn update_after_ack(&self, client_msg_id: &str, message: &IMMessage) -> Result<()> {
        let ownership = self.reserve_write().await?;
        if loads_messages_on_demand(&self.account) {
            self.restore_ids(vec![client_msg_id.to_owned(), message.server_id.clone()])
                .await?;
        }
        self.inner.update_after_ack(client_msg_id, message).await?;
        // Persist the merged row so local-only attributes (plugin card state) survive the ACK.
        let lookup_id = if message.server_id.trim().is_empty() {
            client_msg_id.trim()
        } else {
            message.server_id.trim()
        };
        let message = self
            .get_by_any_message_id(lookup_id)
            .await?
            .unwrap_or_else(|| message.clone());
        self.persist_message_now(&message, ownership).await?;
        Ok(())
    }
}

#[async_trait]
impl MessageStore for PersistingMessageStore {
    async fn apply_edit_event(
        &self,
        message_id: &str,
        new_content: Vec<u8>,
        event_seq: Option<u64>,
    ) -> Result<EditApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_edit_event(message_id, new_content, event_seq)
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership).await?;
        }
        Ok(applied)
    }

    async fn apply_mark_event(
        &self,
        message_id: &str,
        mark_type: i32,
        color: Option<&str>,
        set_mark: bool,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_mark_event(message_id, mark_type, color, set_mark, event_seq)
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership).await?;
        }
        Ok(applied)
    }

    async fn apply_reaction_event(
        &self,
        conversation_id: &str,
        message_id: &str,
        user_id: &str,
        emoji: &str,
        action: i32,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_reaction_event(
                conversation_id,
                message_id,
                user_id,
                emoji,
                action,
                event_seq,
            )
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership).await?;
        }
        Ok(applied)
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
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_retention_scheduled_event(message_id, policy, state, scheduled_at, event_seq)
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership).await?;
        }
        Ok(applied)
    }

    async fn apply_retention_expired_event(
        &self,
        message_id: &str,
        state: &MessageRetentionState,
        expired_at: i64,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_retention_expired_event(message_id, state, expired_at, event_seq)
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership).await?;
        }
        Ok(applied)
    }

    async fn apply_retention_purged_event(
        &self,
        message_id: &str,
        state: &MessageRetentionState,
        purged_at: i64,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_retention_purged_event(message_id, state, purged_at, event_seq)
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership).await?;
        }
        Ok(applied)
    }

    async fn mark_outgoing_read_upto_seq(
        &self,
        conversation_id: &str,
        sender_user_id: &str,
        read_seq: u64,
    ) -> Result<()> {
        let ownership = self.reserve_write().await?;
        self.persist_outgoing_read_updates(conversation_id, sender_user_id, read_seq, ownership)
            .await
    }

    async fn reconcile_outgoing_read_by_peer_seq(
        &self,
        conversation_id: &str,
        sender_user_id: &str,
        peer_read_seq: u64,
    ) -> Result<()> {
        let ownership = self.reserve_write().await?;
        self.persist_outgoing_read_updates(
            conversation_id,
            sender_user_id,
            peer_read_seq,
            ownership,
        )
        .await
    }

    async fn apply_reaction(
        &self,
        conversation_id: &str,
        message_server_id: &str,
        user_id: &str,
        emoji: &str,
        action: i32,
    ) -> Result<()> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_server_id).await?;
        self.inner
            .apply_reaction(conversation_id, message_server_id, user_id, emoji, action)
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_server_id).await? {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(())
    }

    async fn list_reactions(
        &self,
        message_server_ids: &[String],
    ) -> Result<HashMap<String, Vec<ReactionEntry>>> {
        let _write = self.reserve_write().await?;
        if loads_messages_on_demand(&self.account) {
            self.restore_ids(self.inner.missing_message_ids(message_server_ids).await)
                .await?;
        }
        self.finish_read(self.inner.list_reactions(message_server_ids).await)
            .await
    }

    async fn set_message_flag(
        &self,
        message_id: &str,
        flag_key: &str,
        enabled: bool,
    ) -> Result<()> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        self.inner
            .set_message_flag(message_id, flag_key, enabled)
            .await?;
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(())
    }

    async fn apply_pin_event(
        &self,
        message_id: &str,
        enabled: bool,
        event_seq: Option<u64>,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_pin_event(message_id, enabled, event_seq)
            .await?;
        // Retry persistence even when memory already applied this version before a failed host write.
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(applied)
    }

    async fn apply_plugin_message_state(
        &self,
        message_id: &str,
        state: &PluginMessageState,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_plugin_message_state(message_id, state)
            .await?;
        // Retry persistence even when memory already applied this version before a failed host write.
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(applied)
    }

    async fn apply_plugin_shared_state(
        &self,
        message_id: &str,
        state: &SharedState,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self
            .inner
            .apply_plugin_shared_state(message_id, state)
            .await?;
        // Retry persistence even when memory already applied this version before a failed host write.
        if let Some(message) = self.get_by_any_message_id(message_id).await? {
            self.persist_message_now(&message, ownership.clone())
                .await?;
        }
        Ok(applied)
    }

    async fn update_text_preview(
        &self,
        message_id: &str,
        preview: &str,
    ) -> Result<OperationApplyResult> {
        let ownership = self.reserve_write().await?;
        self.restore_mutation_target(message_id).await?;
        let applied = self.inner.update_text_preview(message_id, preview).await?;
        if applied == OperationApplyResult::Applied
            && let Some(message) = self.get_by_any_message_id(message_id).await?
        {
            self.persist_message_now(&message, ownership).await?;
        }
        Ok(applied)
    }
}
