use super::*;
use crate::extension::storage::cache::ConversationCache;

pub(super) fn clear_retained_conversation_preview(
    conversation: &mut Conversation,
    message: &IMMessage,
) {
    if message
        .retention_state
        .as_ref()
        .is_some_and(retention_hides_content)
        && conversation.last_message_id.as_deref()
            == Some(MemoryMessageStore::storage_key(message).as_str())
    {
        conversation.last_message_preview = None;
        if let Some(preview) = &mut conversation.last_message {
            preview.text.clear();
        }
    }
}

pub struct MemoryConversationStore {
    pub(super) messages: Arc<RwLock<MemoryMessageRows>>,
    pub(super) data: RwLock<HashMap<String, Conversation>>,
    pub(super) materialized_max_seq: RwLock<HashMap<String, u64>>,
    member_nicknames: RwLock<HashMap<crate::domain::MemberKey, String>>,
}

impl MemoryConversationStore {
    pub fn new() -> Self {
        Self {
            messages: Arc::new(RwLock::new(MemoryMessageRows::default())),
            data: RwLock::new(HashMap::new()),
            materialized_max_seq: RwLock::new(HashMap::new()),
            member_nicknames: RwLock::new(HashMap::new()),
        }
    }
}

impl Default for MemoryConversationStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ConversationReader for MemoryConversationStore {
    async fn get(&self, conversation_id: &str) -> Result<Option<Conversation>> {
        Ok(self.data.read().await.get(conversation_id).cloned())
    }

    async fn get_many(&self, conversation_ids: &[String]) -> Result<Vec<Conversation>> {
        let data = self.data.read().await;
        Ok(conversation_ids
            .iter()
            .filter_map(|id| data.get(id).cloned())
            .collect())
    }

    async fn list(&self) -> Result<Vec<Conversation>> {
        let mut list: Vec<Conversation> = self.data.read().await.values().cloned().collect();
        list.sort_by(|a, b| {
            match (
                b.is_pinned.cmp(&a.is_pinned),
                b.last_message_at.cmp(&a.last_message_at),
            ) {
                (std::cmp::Ordering::Equal, o) => o,
                (p, _) => p,
            }
        });
        Ok(list)
    }

    async fn member_nicknames(
        &self,
        pairs: &[crate::domain::MemberKey],
    ) -> Result<HashMap<crate::domain::MemberKey, String>> {
        let nicknames = self.member_nicknames.read().await;
        Ok(pairs
            .iter()
            .filter_map(|pair| {
                nicknames
                    .get(pair)
                    .map(|nickname| (pair.clone(), nickname.clone()))
            })
            .collect())
    }
}

#[async_trait]
impl ConversationWriter for MemoryConversationStore {
    async fn commit_message_projection(
        &self,
        expected: &Conversation,
        projected: &Conversation,
    ) -> Result<bool> {
        let seq = crate::domain::message_projection_receipt(projected)?.materialized_seq;
        let mut data = self.data.write().await;
        let Some(current) = data.get_mut(&expected.conversation_id) else {
            return Ok(false);
        };
        if !crate::domain::message_projection_matches(current, expected) {
            return Ok(false);
        }
        crate::domain::copy_message_projection(current, projected);
        drop(data);
        let mut materialized = self.materialized_max_seq.write().await;
        let value = materialized
            .entry(projected.conversation_id.clone())
            .or_default();
        *value = (*value).max(seq);
        Ok(true)
    }

    async fn save_batch(&self, conversations: &[Conversation]) -> Result<()> {
        for conversation in conversations {
            if conversation.conversation_id.trim().is_empty() {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "conversationId 不能为空",
                ));
            }
        }

        let messages = self.messages.read().await;
        let mut data = self.data.write().await;
        for conv in conversations {
            let mut merged =
                merge_incoming_conversation_summary(data.get(&conv.conversation_id), conv);
            if let Some(message) = merged
                .last_message_id
                .as_ref()
                .and_then(|id| messages.get(id))
            {
                clear_retained_conversation_preview(&mut merged, message);
            }
            data.insert(merged.conversation_id.clone(), merged);
        }
        Ok(())
    }

    async fn save_one(&self, conversation: &Conversation) -> Result<()> {
        ConversationWriter::save_batch(self, std::slice::from_ref(conversation)).await
    }

    async fn save_authoritative_user_settings(&self, conversation: &Conversation) -> Result<()> {
        if conversation.conversation_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversationId 不能为空",
            ));
        }
        let messages = self.messages.read().await;
        let mut data = self.data.write().await;
        let mut merged = merge_authoritative_user_settings(
            data.get(&conversation.conversation_id),
            conversation,
        );
        if let Some(message) = merged
            .last_message_id
            .as_ref()
            .and_then(|id| messages.get(id))
        {
            clear_retained_conversation_preview(&mut merged, message);
        }
        data.insert(merged.conversation_id.clone(), merged);
        Ok(())
    }

    async fn update_unread(
        &self,
        conversation_id: &str,
        unread_count: u32,
        last_read_seq: u64,
    ) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get(conversation_id) {
            let mut updated = conv.clone();
            updated.unread_count = unread_count;
            updated.last_read_seq = last_read_seq;
            if unread_count == 0 {
                updated.mention_count = 0;
                updated.mention_me = false;
            }
            data.insert(conversation_id.to_string(), updated);
        }
        Ok(())
    }

    async fn set_pinned(&self, conversation_id: &str, pinned: bool) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get(conversation_id) {
            let mut updated = conv.clone();
            updated.is_pinned = pinned;
            data.insert(conversation_id.to_string(), updated);
        }
        Ok(())
    }

    async fn set_muted(&self, conversation_id: &str, muted: bool) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get(conversation_id) {
            let mut updated = conv.clone();
            updated.is_muted = muted;
            data.insert(conversation_id.to_string(), updated);
        }
        Ok(())
    }

    async fn set_notify_all(&self, conversation_id: &str, enabled: bool) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get(conversation_id) {
            let mut updated = conv.clone();
            crate::domain::set_notify_all(&mut updated, enabled);
            data.insert(conversation_id.to_string(), updated);
        }
        Ok(())
    }

    async fn set_archived(&self, conversation_id: &str, archived: bool) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get(conversation_id) {
            let mut updated = conv.clone();
            updated.is_archived = archived;
            data.insert(conversation_id.to_string(), updated);
        }
        Ok(())
    }

    async fn mark_unread(&self, conversation_id: &str) -> Result<u32> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get(conversation_id) {
            let mut updated = conv.clone();
            if updated.max_seq > 0 {
                updated.last_read_seq = updated.max_seq.saturating_sub(1);
            }
            updated.unread_count = 1;
            data.insert(conversation_id.to_string(), updated.clone());
            return Ok(updated.unread_count);
        }
        Ok(0)
    }

    async fn update_draft(&self, conversation_id: &str, draft: Option<&str>) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get(conversation_id) {
            let mut updated = conv.clone();
            updated.draft = draft.map(String::from);
            data.insert(conversation_id.to_string(), updated);
        }
        Ok(())
    }

    async fn delete(&self, conversation_id: &str) -> Result<()> {
        self.data.write().await.remove(conversation_id);
        self.materialized_max_seq
            .write()
            .await
            .remove(conversation_id);
        self.member_nicknames
            .write()
            .await
            .retain(|(conversation, _), _| conversation != conversation_id);
        Ok(())
    }

    async fn save_member_nicknames(
        &self,
        snapshots: &[crate::domain::ParticipantDisplaySnapshot],
    ) -> Result<Vec<String>> {
        let mut nicknames = self.member_nicknames.write().await;
        let mut changed: Vec<String> = Vec::new();
        for snapshot in snapshots.iter().filter_map(|s| s.normalized()) {
            let key = (snapshot.conversation_id.clone(), snapshot.user_id.clone());
            let differs = if snapshot.nickname.is_empty() {
                nicknames.remove(&key).is_some()
            } else {
                nicknames.insert(key, snapshot.nickname.clone()).as_deref()
                    != Some(snapshot.nickname.as_str())
            };
            if differs && !changed.contains(&snapshot.conversation_id) {
                changed.push(snapshot.conversation_id);
            }
        }
        Ok(changed)
    }

    async fn apply_user_profile_snapshot(
        &self,
        user_id: &str,
        _nickname: &str,
        avatar_url: &str,
    ) -> Result<Vec<String>> {
        let user_id = user_id.trim();
        let mut data = self.data.write().await;
        let mut affected = Vec::new();
        for conversation in data.values_mut() {
            if !crate::domain::conversation_shows_person(conversation, user_id) {
                continue;
            }
            if conversation.conversation_type.is_single_chat_conversation()
                && conversation.channel_id.trim() == user_id
            {
                conversation.avatar_url = avatar_url.to_string();
            }
            if conversation.last_sender_id.as_deref().map(str::trim) == Some(user_id) {
                conversation.last_sender_avatar_url = avatar_url.to_string();
            }
            affected.push(conversation.conversation_id.clone());
        }
        affected.sort();
        Ok(affected)
    }

    async fn merge_conversation_identity(
        &self,
        from_conversation_id: &str,
        to_conversation_id: &str,
    ) -> Result<()> {
        let from = from_conversation_id.trim();
        let to = to_conversation_id.trim();
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(());
        }
        {
            let messages = self.messages.read().await;
            let mut data = self.data.write().await;
            let Some(mut source) = data.remove(from) else {
                return Ok(());
            };
            // 旧行的名字可能是它自己的 id；换到新 id 下就再也认不出来，所以先按旧 id 清掉。
            source.display_name =
                crate::domain::business_name(&source.display_name, &[&source.channel_id, from]);
            source.conversation_id = to.to_string();
            match data.get_mut(to) {
                Some(target) => {
                    if target.channel_id.trim().is_empty() {
                        target.channel_id = source.channel_id;
                    }
                    if target.display_name.trim().is_empty() {
                        target.display_name = source.display_name;
                    }
                    if target.avatar_url.trim().is_empty() {
                        target.avatar_url = source.avatar_url;
                    }
                    if target.account.remark.is_none() {
                        target.account.remark = source.account.remark;
                    }
                    if target.draft.is_none() {
                        target.draft = source.draft;
                    }
                    if source.max_seq > target.max_seq {
                        target.max_seq = source.max_seq;
                        target.last_message_id = source.last_message_id;
                        target.last_sender_id = source.last_sender_id;
                        target.last_message_at = source.last_message_at;
                        target.last_message_preview = source.last_message_preview;
                    }
                    target.unread_count = target.unread_count.max(source.unread_count);
                    target.last_read_seq = target.last_read_seq.max(source.last_read_seq);
                    target.visible_after_seq =
                        target.visible_after_seq.max(source.visible_after_seq);
                    target.is_pinned |= source.is_pinned;
                    target.is_muted |= source.is_muted;
                    target.is_archived |= source.is_archived;
                    target.version = target.version.max(source.version);
                    target.updated_at = target.updated_at.max(source.updated_at);
                    target.updated_at_ts = target.updated_at_ts.max(source.updated_at_ts);
                    for (key, value) in source.ext {
                        target.ext.entry(key).or_insert(value);
                    }
                }
                None => {
                    data.insert(to.to_string(), source);
                }
            }
            if let Some(target) = data.get_mut(to)
                && let Some(message) = target
                    .last_message_id
                    .as_ref()
                    .and_then(|id| messages.get(id))
            {
                clear_retained_conversation_preview(target, message);
            }
        }
        let mut max_seq = self.materialized_max_seq.write().await;
        let source_seq = max_seq.remove(from).unwrap_or_default();
        if source_seq > 0 {
            let target_seq = max_seq.entry(to.to_string()).or_default();
            *target_seq = (*target_seq).max(source_seq);
        }
        Ok(())
    }

    async fn clear_local_chat_history(
        &self,
        conversation_id: &str,
        cleared_through_seq: u64,
    ) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(conv) = data.get_mut(conversation_id) {
            conv.last_message_id = None;
            conv.last_sender_id = None;
            conv.last_message_preview = None;
            conv.last_message_at = None;
            conv.unread_count = 0;
            // 与 SQLite 同一口径：清空到的水位算读过，之后的摘要不再把被清掉的消息算回未读和角标。
            conv.last_read_seq = conv.last_read_seq.max(cleared_through_seq);
            conv.max_seq = conv.max_seq.max(cleared_through_seq);
            conv.visible_after_seq = conv.visible_after_seq.max(cleared_through_seq);
            if cleared_through_seq > 0 {
                crate::domain::set_local_cleared_through_seq(&mut conv.ext, cleared_through_seq);
            }
        }
        self.materialized_max_seq
            .write()
            .await
            .remove(conversation_id);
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
        let messages = self.messages.read().await;
        let mut data = self.data.write().await;
        if let Some(c) = data.get_mut(conversation_id) {
            let current_seq = c.max_seq;
            let current_time = c.last_message_at.unwrap_or(0);
            let should_replace = max_seq >= current_seq || last_message_at >= current_time;
            if should_replace {
                c.last_message_id = Some(last_message_id.to_string());
                c.last_sender_id = Some(last_sender_id.to_string());
                c.last_message_at = Some(last_message_at);
                c.last_message_preview = last_message_preview.map(String::from);
            }
            c.max_seq = c.max_seq.max(max_seq);
            if let Some(message) = c.last_message_id.as_ref().and_then(|id| messages.get(id)) {
                clear_retained_conversation_preview(c, message);
            }
        }
        if max_seq > 0 {
            let mut materialized = self.materialized_max_seq.write().await;
            let current = materialized.entry(conversation_id.to_string()).or_default();
            *current = (*current).max(max_seq);
        }
        Ok(())
    }

    async fn recompute_unread_for_user(
        &self,
        _conversation_id: &str,
        _current_user_id: &str,
    ) -> Result<()> {
        Ok(())
    }

    async fn get_local_max_seq(&self, conversation_id: &str) -> Result<u64> {
        Ok(self
            .materialized_max_seq
            .read()
            .await
            .get(conversation_id)
            .copied()
            .unwrap_or_default())
    }
}

#[async_trait]
impl ConversationCache for MemoryConversationStore {
    /// Publish only the preview fields committed with message rows. Applying a remote
    /// summary merge here would also acknowledge settings and adjust unread receipts.
    async fn install_staged_previews(&self, committed: Vec<Conversation>) {
        let mut data = self.data.write().await;
        for staged in committed {
            match data.entry(staged.conversation_id.clone()) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(staged);
                }
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    let current = entry.get_mut();
                    current.max_seq = staged.max_seq;
                    current.last_message_id = staged.last_message_id;
                    current.last_sender_id = staged.last_sender_id;
                    current.last_message_at = staged.last_message_at;
                    current.last_message_preview = staged.last_message_preview;
                    current.last_message = staged.last_message;
                    current.updated_at = staged.updated_at;
                    current.updated_at_ts = staged.updated_at_ts;
                }
            }
        }
    }

    /// Mirror the outcome of a host-side projection transaction, including a
    /// conflicting write from another tab. The next CAS reads that durable row.
    async fn install_persisted_conversation(
        &self,
        id: &str,
        row: Option<Conversation>,
    ) -> Result<()> {
        let Some(row) = row else {
            return self.delete(id).await;
        };
        if row.conversation_id != id {
            return Err(CoreSdkError::system(
                "projection reply changed conversation identity",
            ));
        }
        let seq = crate::domain::message_projection_receipt(&row)?.materialized_seq;
        self.data.write().await.insert(id.to_owned(), row);
        let mut materialized = self.materialized_max_seq.write().await;
        let watermark = materialized.entry(id.to_owned()).or_default();
        *watermark = (*watermark).max(seq);
        Ok(())
    }

    /// Restore trusted local receipts along with the persisted conversation state.
    async fn restore_local_snapshot(&self, conversations: &[Conversation]) -> Result<()> {
        self.save_batch(conversations).await?;
        let messages = self.messages.read().await;
        let mut data = self.data.write().await;
        for persisted in conversations {
            if let Some(current) = data.get_mut(&persisted.conversation_id) {
                crate::domain::preserve_message_projection(Some(persisted), None, current);
                crate::domain::set_read_intent(current, crate::domain::pending_read_seq(persisted));
                if let Some(message) = current
                    .last_message_id
                    .as_ref()
                    .and_then(|id| messages.get(id))
                {
                    clear_retained_conversation_preview(current, message);
                }
            }
        }
        Ok(())
    }
}
