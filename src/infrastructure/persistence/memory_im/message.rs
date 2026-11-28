use super::*;
use crate::extension::storage::cache::MessageCache;

pub struct MemoryMessageStore {
    pub(super) data: Arc<RwLock<MemoryMessageRows>>,
    pub(super) conversations: Arc<MemoryConversationStore>,
}

impl MemoryMessageStore {
    pub fn new() -> Self {
        Self::with_conversations(Arc::new(MemoryConversationStore::new()))
    }

    pub fn with_conversations(conversations: Arc<MemoryConversationStore>) -> Self {
        Self {
            data: conversations.messages.clone(),
            conversations,
        }
    }

    pub(super) async fn clear_retained_preview(&self, message: &IMMessage) {
        if !message
            .retention_state
            .as_ref()
            .is_some_and(retention_hides_content)
        {
            return;
        }
        let mut conversations = self.conversations.data.write().await;
        if let Some(conversation) = conversations.get_mut(&message.conversation_id) {
            clear_retained_conversation_preview(conversation, message);
        }
    }

    pub(super) fn update_message_content(message: &mut IMMessage, new_content: Vec<u8>) {
        message.encoded_content = new_content;
        message.is_edited = true;
        let decoded = decode_content_bytes(&message.encoded_content).ok();
        message.text_preview = decoded
            .as_ref()
            .map(|content| content.text_preview())
            .unwrap_or_default();
        message.content = decoded.as_ref().and_then(decoded_content_to_elem);
        enforce_retention_visibility(message);
    }

    pub(super) fn merged_outgoing(
        data: &MemoryMessageRows,
        client_msg_id: &str,
        message: &IMMessage,
    ) -> IMMessage {
        let mut message = message.clone();
        let ack_client_msg_id = client_msg_id.trim();
        if message.client_msg_id.trim().is_empty() && !ack_client_msg_id.is_empty() {
            message.client_msg_id = ack_client_msg_id.to_string();
        }
        // 整行替换乐观写入行；本地插件卡片状态随行带过去。
        if let Some(stored) = data
            .get(&message.server_id)
            .filter(|stored| !message.server_id.is_empty() && stored.server_id == message.server_id)
        {
            merge_message_event_state(&mut message, stored);
        }
        let stored_client_id = message.client_msg_id.clone();
        let other_id = (stored_client_id != ack_client_msg_id).then_some(stored_client_id.as_str());
        let candidates = data
            .client_rows(ack_client_msg_id)
            .chain(other_id.into_iter().flat_map(|id| data.client_rows(id)));
        for (stored_key, stored) in candidates {
            if !message.server_id.is_empty()
                && stored_key == message.server_id
                && stored.server_id == message.server_id
            {
                continue;
            }
            if stored.sender_id == message.sender_id
                && stored.conversation_id == message.conversation_id
            {
                merge_message_event_state(&mut message, stored);
            }
        }
        enforce_retention_visibility(&mut message);
        message
    }

    pub(super) fn storage_key(message: &IMMessage) -> String {
        if !message.server_id.is_empty() {
            message.server_id.clone()
        } else {
            message.client_msg_id.clone()
        }
    }

    pub(super) fn remove_conflicting_client_msg_rows(
        data: &mut MemoryMessageRows,
        client_msg_id: &str,
        keep_key: &str,
        conversation_id: &str,
        sender_id: &str,
    ) {
        data.remove_client_rows(client_msg_id, |key, stored| {
            key != keep_key
                && stored.conversation_id == conversation_id
                && stored.sender_id == sender_id
        });
    }

    pub(super) fn remove_conflicting_local_client_msg_rows(
        data: &mut MemoryMessageRows,
        client_msg_id: &str,
        keep_key: &str,
        conversation_id: &str,
        sender_id: &str,
    ) {
        let client_msg_id = client_msg_id.trim();
        if client_msg_id.is_empty() {
            return;
        }
        data.remove_client_rows(client_msg_id, |key, stored| {
            key != keep_key
                && stored.conversation_id == conversation_id
                && stored.sender_id == sender_id
                && stored.local_state.is_local
                && !stored.local_state.failed
                && (stored.local_state.sending || stored.local_state.uploading)
        });
    }

    pub(super) fn get_mut_by_any_message_id<'a>(
        data: &'a mut MemoryMessageRows,
        message_id: &str,
    ) -> Option<&'a mut IMMessage> {
        if data.get(message_id).is_some() {
            return data.get_mut(message_id);
        }
        let key = {
            let mut matches = data.client_rows(message_id);
            let key = matches.next()?.0;
            matches.next().is_none().then(|| key.to_owned())?
        };
        data.get_mut(&key)
    }
    pub(super) fn get_mut_by_server_or_local_id<'a>(
        data: &'a mut MemoryMessageRows,
        message_id: &str,
    ) -> Option<&'a mut IMMessage> {
        Self::get_mut_by_any_message_id(data, message_id)
            .filter(|message| message.server_id == message_id || message.local_state.is_local)
    }
}

impl Default for MemoryMessageStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl MessageReader for MemoryMessageStore {
    async fn get(&self, message_id: &str) -> Result<Option<IMMessage>> {
        Ok(self.data.read().await.get(message_id).cloned())
    }

    async fn get_by_message_key(
        &self,
        key: &crate::domain::MessageKey,
    ) -> Result<Option<IMMessage>> {
        let data = self.data.read().await;
        let mut matches = data
            .client_rows(&key.client_msg_id)
            .map(|(_, row)| row)
            .filter(|row| {
                row.conversation_id == key.conversation_id && row.sender_id == key.sender_id
            });
        let first = matches.next().cloned();
        Ok(if matches.next().is_none() {
            first
        } else {
            None
        })
    }

    async fn get_by_client_msg_id(&self, client_msg_id: &str) -> Result<Option<IMMessage>> {
        let data = self.data.read().await;
        let mut matches = data.client_rows(client_msg_id);
        let message = matches.next().map(|(_, row)| row);
        Ok(if matches.next().is_none() {
            message.cloned()
        } else {
            None
        })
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
        let data = self.data.read().await;
        let bound = if before_seq == 0 {
            u64::MAX
        } else {
            before_seq
        };
        let is_latest = before_seq == 0 || before_seq >= i64::MAX as u64;
        let mut rows: Vec<_> = data
            .conversation(conversation_id)
            .filter(|message| {
                message.conversation_seq < bound && (is_latest || message.conversation_seq > 0)
            })
            .collect();
        let compare = |left: &&IMMessage, right: &&IMMessage| {
            if is_latest {
                IMMessage::compare_for_latest_window_desc(left, right)
            } else {
                right.conversation_seq.cmp(&left.conversation_seq)
            }
        };
        let limit = limit as usize;
        // IndexedDB's hot window uses this store. Clone and order only the rows the caller shows.
        if rows.len() > limit {
            rows.select_nth_unstable_by(limit, compare);
            rows.truncate(limit);
        }
        rows.sort_by(compare);
        Ok(rows.into_iter().cloned().collect())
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
        let data = self.data.read().await;
        let mut msgs: Vec<_> = data
            .conversation(conversation_id)
            .filter(|m| m.conversation_seq > after_seq)
            .collect();
        let limit = limit as usize;
        if msgs.len() > limit {
            msgs.select_nth_unstable_by_key(limit, |m| m.conversation_seq);
            msgs.truncate(limit);
        }
        msgs.sort_by_key(|m| m.conversation_seq);
        Ok(msgs.into_iter().cloned().collect())
    }

    async fn oldest_conversation_seq(&self, conversation_id: &str) -> Result<Option<u64>> {
        Ok(self
            .data
            .read()
            .await
            .conversation(conversation_id)
            .filter(|message| message.conversation_seq > 0)
            .map(|message| message.conversation_seq)
            .min())
    }

    async fn search(&self, keyword: &str, limit: u32) -> Result<Vec<IMMessage>> {
        self.search_by_query(&crate::domain::MessageSearchQuery::text(keyword, limit))
            .await
    }

    async fn search_in_conversation(
        &self,
        conversation_id: &str,
        keyword: &str,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.search_by_query(&crate::domain::MessageSearchQuery::in_conversation(
            conversation_id,
            keyword,
            limit,
        ))
        .await
    }

    async fn search_by_query(
        &self,
        query: &crate::domain::MessageSearchQuery,
    ) -> Result<Vec<IMMessage>> {
        self.search_with_history_floors(query, &HashMap::new())
            .await
    }
}

impl MemoryMessageStore {
    pub(super) async fn search_with_history_floors(
        &self,
        query: &crate::domain::MessageSearchQuery,
        floors: &HashMap<String, u64>,
    ) -> Result<Vec<IMMessage>> {
        use crate::domain::message::policy::search_projection::{
            elem_search_text, message_type_values_for_search, search_text_for_content_bytes,
        };
        let keyword = query.normalized_keyword();
        let types = message_type_values_for_search(&query.kinds);
        let time = |m: &IMMessage| {
            if m.created_at > 0 {
                m.created_at
            } else if m.client_created_at > 0 {
                m.client_created_at
            } else {
                m.local_state.sort_ts
            }
        };
        let data = self.data.read().await;
        let scope = query
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let messages: Box<dyn Iterator<Item = &IMMessage> + Send> = match scope {
            Some(id) => Box::new(data.conversation(id)),
            None => Box::new(data.values()),
        };
        let mut results: Vec<_> = messages
            .filter(|m| {
                let floor = floors.get(&m.conversation_id).copied().unwrap_or(0);
                if !crate::domain::message_visible_after_clear(m, floor) {
                    return false;
                }
                if !query.include_recalled && m.is_recalled {
                    return false;
                }
                if query
                    .sender_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_some_and(|id| m.sender_id != id)
                {
                    return false;
                }
                if !types.is_empty() && !types.contains(&m.message_type) {
                    return false;
                }
                if query.from_time.is_some_and(|t| time(m) < t)
                    || query.to_time.is_some_and(|t| time(m) > t)
                {
                    return false;
                }
                keyword.as_ref().is_none_or(|kw| {
                    m.content
                        .as_ref()
                        .and_then(elem_search_text)
                        .or_else(|| search_text_for_content_bytes(&m.encoded_content))
                        .or_else(|| m.text_for_storage())
                        .is_some_and(|text| text.to_lowercase().contains(kw))
                        || m.attributes
                            .get("contentText")
                            .is_some_and(|text| text.to_lowercase().contains(kw))
                })
            })
            .collect();
        let compare = |a: &&IMMessage, b: &&IMMessage| {
            time(b)
                .cmp(&time(a))
                .then_with(|| b.conversation_seq.cmp(&a.conversation_seq))
                .then_with(|| a.server_id.cmp(&b.server_id))
        };
        let limit = query.normalized_limit() as usize;
        if results.len() > limit {
            results.select_nth_unstable_by(limit, compare);
            results.truncate(limit);
        }
        results.sort_by(compare);
        Ok(results.into_iter().cloned().collect())
    }
}

#[async_trait]
impl MessageWriter for MemoryMessageStore {
    async fn save_batch(&self, messages: &[IMMessage]) -> Result<()> {
        let mut data = self.data.write().await;
        for msg in messages {
            let key = Self::storage_key(msg);
            let existing = data
                .get(&msg.server_id)
                .filter(|stored| {
                    !msg.server_id.trim().is_empty() && stored.server_id == msg.server_id
                })
                .or_else(|| {
                    data.client_rows(&msg.client_msg_id)
                        .map(|(_, row)| row)
                        .find(|stored| {
                            !msg.client_msg_id.trim().is_empty()
                                && stored.conversation_id == msg.conversation_id
                                && stored.sender_id == msg.sender_id
                                && stored.local_state.is_local
                        })
                });
            let mut next = msg.clone();
            if let Some(existing) = existing {
                merge_message_event_state(&mut next, existing);
            }
            enforce_retention_visibility(&mut next);
            Self::remove_conflicting_local_client_msg_rows(
                &mut data,
                &msg.client_msg_id,
                &key,
                &msg.conversation_id,
                &msg.sender_id,
            );
            self.clear_retained_preview(&next).await;
            data.insert(key, next);
        }
        Ok(())
    }

    async fn save_one(&self, message: &IMMessage) -> Result<()> {
        MessageWriter::save_batch(self, std::slice::from_ref(message)).await
    }

    async fn update_status(&self, message_id: &str, status: i32) -> Result<u64> {
        let mut data = self.data.write().await;
        let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, message_id) else {
            return Ok(0);
        };
        message.status = status;
        if status == MessageStatus::Recalled as i32 {
            message.is_recalled = true;
        }
        Ok(1)
    }

    async fn update_content(&self, message_id: &str, new_content: Vec<u8>) -> Result<bool> {
        Ok(self.apply_edit_event(message_id, new_content, None).await? == EditApplyResult::Applied)
    }

    async fn delete(&self, message_id: &str) -> Result<()> {
        let mut data = self.data.write().await;
        if let Some(message) = Self::get_mut_by_server_or_local_id(&mut data, message_id) {
            let key = Self::storage_key(message);
            data.remove(&key);
        }
        Ok(())
    }

    async fn rewrite_conversation_id(
        &self,
        from_conversation_id: &str,
        to_conversation_id: &str,
    ) -> Result<u64> {
        let from = from_conversation_id.trim();
        let to = to_conversation_id.trim();
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(0);
        }
        Ok(self.data.write().await.move_conversation(from, to))
    }

    async fn update_after_ack(&self, client_msg_id: &str, message: &IMMessage) -> Result<()> {
        let mut data = self.data.write().await;
        let message = Self::merged_outgoing(&data, client_msg_id, message);
        let key = Self::storage_key(&message);
        let ack_client_msg_id = client_msg_id.trim();
        Self::remove_conflicting_client_msg_rows(
            &mut data,
            ack_client_msg_id,
            &key,
            &message.conversation_id,
            &message.sender_id,
        );
        Self::remove_conflicting_client_msg_rows(
            &mut data,
            &message.client_msg_id,
            &key,
            &message.conversation_id,
            &message.sender_id,
        );
        self.clear_retained_preview(&message).await;
        data.insert(key, message);
        Ok(())
    }
}

#[async_trait]
impl MessageCache for MemoryMessageStore {
    /// Copies only rows that need persistence; the caller owns write serialization.
    async fn outgoing_read_updates(
        &self,
        conversation_id: &str,
        sender_user_id: &str,
        read_seq: u64,
    ) -> Vec<IMMessage> {
        let data = self.data.read().await;
        data.conversation(conversation_id.trim())
            .filter(|message| {
                message.sender_id == sender_user_id.trim()
                    && message.conversation_seq > 0
                    && message.conversation_seq <= read_seq
            })
            .filter_map(|message| {
                if message.is_read && message.status != MessageStatus::Created as i32 {
                    return None;
                }
                let mut message = message.clone();
                mark_outgoing_message_read(&mut message, conversation_id, sender_user_id, read_seq)
                    .then_some(message)
            })
            .collect()
    }

    /// Fill gaps from a durable read without reverting changes already applied in this store.
    async fn restore_missing_messages(&self, messages: Vec<IMMessage>) {
        if messages.is_empty() {
            return;
        }
        let mut data = self.data.write().await;
        for mut message in messages {
            let key = Self::storage_key(&message);
            if data.get(&key).is_none() {
                enforce_retention_visibility(&mut message);
                data.insert(key, message);
            }
        }
    }

    async fn missing_message_ids(&self, ids: &[String]) -> Vec<String> {
        let data = self.data.read().await;
        ids.iter()
            .filter(|id| data.get(id).is_none())
            .cloned()
            .collect()
    }

    /// Search with visibility enforced before applying the requested limit.
    async fn search_visible(
        &self,
        query: &crate::domain::MessageSearchQuery,
        conversations: &dyn ConversationReader,
    ) -> Result<Vec<IMMessage>> {
        let scope = query
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let rows = match scope {
            Some(id) => conversations.get_stored_many(&[id.to_owned()]).await?,
            None => conversations.list().await?,
        };
        let floors = rows
            .into_iter()
            .filter_map(|conversation| {
                let floor = crate::domain::sync_visibility_floor(&conversation);
                (floor > 0).then_some((conversation.conversation_id, floor))
            })
            .collect();
        self.search_with_history_floors(query, &floors).await
    }
}
