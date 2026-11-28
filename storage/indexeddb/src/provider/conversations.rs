use super::*;

#[async_trait]
impl ConversationReader for PersistingConversationStore {
    async fn get_stored_many(&self, conversation_ids: &[String]) -> Result<Vec<Conversation>> {
        let _write = self.reserve_write().await?;
        self.inner.get_many(conversation_ids).await
    }

    async fn get(&self, conversation_id: &str) -> Result<Option<Conversation>> {
        let _write = self.reserve_write().await?;
        if loads_messages_on_demand() {
            return self.inner.get(conversation_id).await;
        }
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            repair_single_chat_message_alias_for_conversation(
                &self.user_id,
                &self.messages,
                &conversation,
                &self.writes,
                Some(_write.clone()),
            )
            .await?;
            if let Some(hydrated) = hydrate_conversation_latest_from_messages(
                &self.user_id,
                &self.messages,
                &self.inner,
                &conversation,
                Some(_write.clone()),
            )
            .await?
            {
                return Ok(Some(hydrated));
            }
        }
        self.inner.get(conversation_id).await
    }

    async fn list(&self) -> Result<Vec<Conversation>> {
        let _write = self.reserve_write().await?;
        if loads_messages_on_demand() {
            return self.inner.list().await;
        }
        repair_single_chat_message_aliases(
            &self.user_id,
            &self.messages,
            &self.inner,
            &self.writes,
            Some(_write.clone()),
        )
        .await?;
        hydrate_all_conversation_latest_from_messages(
            &self.user_id,
            &self.messages,
            &self.inner,
            Some(_write.clone()),
        )
        .await?;
        self.inner.list().await
    }

    async fn member_nicknames(&self, pairs: &[MemberKey]) -> Result<HashMap<MemberKey, String>> {
        self.inner.member_nicknames(pairs).await
    }
}

#[async_trait]
impl ConversationWriter for PersistingConversationStore {
    async fn commit_message_projection(
        &self,
        expected: &Conversation,
        projected: &Conversation,
    ) -> Result<bool> {
        let ownership = self.reserve_write().await?;
        let inner = self.inner.clone();
        let user_id = self.user_id.clone();
        let expected = expected.clone();
        let projected = projected.clone();
        await_storage_write(
            async move {
                let Some(current) = inner.get(&expected.conversation_id).await? else {
                    return Ok(false);
                };
                if !flare_im_core_engine::storage::message_projection_matches(&current, &expected) {
                    return Ok(false);
                }
                let mut next = current;
                flare_im_core_engine::storage::copy_message_projection(&mut next, &projected);
                if let Some(reply) =
                    super::host::commit_projection(&user_id, &expected, &next).await?
                {
                    inner
                        .install_persisted_conversation(
                            &expected.conversation_id,
                            reply.conversation,
                        )
                        .await?;
                    return Ok(reply.committed);
                }
                persist_conversation(&user_id, &next).await?;
                inner.commit_message_projection(&expected, &projected).await
            },
            Some(ownership),
        )
        .await
    }

    async fn save_batch(&self, conversations: &[Conversation]) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.save_batch(conversations).await?;
        for conversation in conversations {
            let user_id = self.user_id.clone();
            let conversation_id = conversation.conversation_id.clone();
            if let Some(conversation) = self.inner.get(&conversation_id).await? {
                persist_conversation_now(&user_id, conversation, Some(_write.clone())).await?;
            }
        }
        Ok(())
    }

    async fn save_one(&self, conversation: &Conversation) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.save_one(conversation).await?;
        let user_id = self.user_id.clone();
        if let Some(conversation) = self.inner.get(&conversation.conversation_id).await? {
            persist_conversation_now(&user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn update_unread(
        &self,
        conversation_id: &str,
        unread_count: u32,
        last_read_seq: u64,
    ) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner
            .update_unread(conversation_id, unread_count, last_read_seq)
            .await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn set_pinned(&self, conversation_id: &str, pinned: bool) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.set_pinned(conversation_id, pinned).await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn set_muted(&self, conversation_id: &str, muted: bool) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.set_muted(conversation_id, muted).await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn set_notify_all(&self, conversation_id: &str, enabled: bool) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.set_notify_all(conversation_id, enabled).await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn set_archived(&self, conversation_id: &str, archived: bool) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.set_archived(conversation_id, archived).await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn mark_unread(&self, conversation_id: &str) -> Result<u32> {
        let _write = self.reserve_write().await?;
        let unread = self.inner.mark_unread(conversation_id).await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(unread)
    }

    async fn update_draft(&self, conversation_id: &str, draft: Option<&str>) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.update_draft(conversation_id, draft).await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn delete(&self, conversation_id: &str) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner.delete(conversation_id).await?;
        // 宿主删会话时连同它的消息一起删；证明这段历史完整的区间不能留下。
        self.timeline_coverage.clear(conversation_id).await?;
        let user_id = self.user_id.clone();
        let conversation_id = conversation_id.to_string();
        await_storage_write(
            async move { delete_conversation(&user_id, &conversation_id).await },
            Some(_write.clone()),
        )
        .await?;
        Ok(())
    }

    async fn merge_conversation_identity(
        &self,
        from_conversation_id: &str,
        to_conversation_id: &str,
    ) -> Result<()> {
        let _write = self.reserve_write().await?;
        let from = from_conversation_id.trim();
        let to = to_conversation_id.trim();
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(());
        }
        self.inner.merge_conversation_identity(from, to).await?;
        let user_id = self.user_id.clone();
        let from = from.to_string();
        let merged = self.inner.get(to).await?;
        await_storage_write(
            async move {
                delete_conversation(&user_id, &from).await?;
                if let Some(conversation) = merged {
                    persist_conversation(&user_id, &conversation).await?;
                }
                Ok(())
            },
            Some(_write.clone()),
        )
        .await?;
        Ok(())
    }

    async fn clear_local_chat_history(
        &self,
        conversation_id: &str,
        cleared_through_seq: u64,
    ) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner
            .clear_local_chat_history(conversation_id, cleared_through_seq)
            .await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn update_last_message(
        &self,
        conversation_id: &str,
        last_message_id: &str,
        last_sender_id: &str,
        last_message_at: u64,
        last_message_preview: Option<&str>,
        max_seq: u64,
    ) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner
            .update_last_message(
                conversation_id,
                last_message_id,
                last_sender_id,
                last_message_at,
                last_message_preview,
                max_seq,
            )
            .await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn recompute_unread_for_user(
        &self,
        conversation_id: &str,
        current_user_id: &str,
    ) -> Result<()> {
        let _write = self.reserve_write().await?;
        self.inner
            .recompute_unread_for_user(conversation_id, current_user_id)
            .await?;
        if let Some(conversation) = self.inner.get(conversation_id).await? {
            persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
        }
        Ok(())
    }

    async fn get_local_max_seq(&self, conversation_id: &str) -> Result<u64> {
        self.inner.get_local_max_seq(conversation_id).await
    }

    /// Member nicknames stay in memory: business SDKs write them again after a reload.
    async fn save_member_nicknames(
        &self,
        snapshots: &[ParticipantDisplaySnapshot],
    ) -> Result<Vec<String>> {
        let _write = self.reserve_write().await?;
        self.inner.save_member_nicknames(snapshots).await
    }

    async fn apply_user_profile_snapshot(
        &self,
        user_id: &str,
        nickname: &str,
        avatar_url: &str,
    ) -> Result<Vec<String>> {
        let _write = self.reserve_write().await?;
        let affected = self
            .inner
            .apply_user_profile_snapshot(user_id, nickname, avatar_url)
            .await?;
        for conversation_id in &affected {
            if let Some(conversation) = self.inner.get(conversation_id).await? {
                persist_conversation_now(&self.user_id, conversation, Some(_write.clone())).await?;
            }
        }
        Ok(affected)
    }
}
