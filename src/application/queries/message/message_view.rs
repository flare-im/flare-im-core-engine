use std::collections::HashMap;
use std::sync::Arc;

use crate::application::queries::people::names::NameRequest;
use crate::domain::conversation::model::ConversationType;
use crate::domain::{Conversation, IMMessage, MessageSearchQuery};
use crate::domain::{
    ConversationStore, MessageStore, UserReader, member_nicknames_apply,
    message_visible_after_clear, real_name, sync_visibility_floor,
};
use crate::error::Result;

pub struct MessageViewAssembler {
    store: Arc<dyn MessageStore>,
    profile_reader: Arc<dyn UserReader>,
    /// Group read summaries of the viewer's own messages (`receipt.readSummary`).
    read_summaries: Option<Arc<crate::application::commands::ReadSummaryService>>,
    /// Where group member nicknames are read from when sender names are projected.
    conversations: Option<Arc<dyn ConversationStore>>,
}

impl MessageViewAssembler {
    pub fn new(store: Arc<dyn MessageStore>, profile_reader: Arc<dyn UserReader>) -> Self {
        Self {
            store,
            profile_reader,
            read_summaries: None,
            conversations: None,
        }
    }

    /// Sender names in group and channel timelines use the members' nicknames, read in
    /// one batch from `conversations`.
    pub(crate) fn with_member_names(mut self, conversations: Arc<dyn ConversationStore>) -> Self {
        self.conversations = Some(conversations);
        self
    }

    /// View messages carry the group read summary of the viewer's own messages,
    /// fetched in the background for the messages views show.
    pub(crate) fn with_read_summaries(
        mut self,
        read_summaries: Arc<crate::application::commands::ReadSummaryService>,
    ) -> Self {
        self.read_summaries = Some(read_summaries);
        self
    }

    pub async fn get(&self, message_id: &str) -> Result<Option<IMMessage>> {
        let Some(mut view) = self.get_visible_message(message_id).await? else {
            return Ok(None);
        };
        self.hydrate_reactions_for_messages(std::slice::from_mut(&mut view))
            .await?;
        self.fill_sender_profiles_for_messages(std::slice::from_mut(&mut view))
            .await?;
        Ok(Some(view))
    }

    pub async fn get_by_key(&self, key: &crate::domain::MessageKey) -> Result<Option<IMMessage>> {
        let Some(mut message) = self.store.get_by_message_key(key).await? else {
            return Ok(None);
        };
        if !message_visible_after_clear(
            &message,
            self.history_visibility_floor(&key.conversation_id).await?,
        ) {
            return Ok(None);
        }
        self.hydrate_reactions_for_messages(std::slice::from_mut(&mut message))
            .await?;
        Ok(Some(message))
    }

    pub async fn get_raw(&self, message_id: &str) -> Result<Option<IMMessage>> {
        let mut msg = self.get_visible_message(message_id).await?;
        if let Some(view) = msg.as_mut() {
            self.hydrate_reactions_for_messages(std::slice::from_mut(view))
                .await?;
        }
        Ok(msg)
    }

    async fn get_visible_message(&self, message_id: &str) -> Result<Option<IMMessage>> {
        let message = crate::domain::MessageLocatorService
            .find_by_any_id(self.store.as_ref(), message_id)
            .await?;
        let Some(message) = message else {
            return Ok(None);
        };
        let floor = self
            .history_visibility_floor(&message.conversation_id)
            .await?;
        Ok(message_visible_after_clear(&message, floor).then_some(message))
    }

    async fn history_visibility_floor(&self, conversation_id: &str) -> Result<u64> {
        let Some(store) = self.conversations.as_ref() else {
            return Ok(0);
        };
        Ok(store
            .get_stored_many(&[conversation_id.to_owned()])
            .await?
            .first()
            .map_or(0, sync_visibility_floor))
    }

    async fn retain_visible_messages(&self, views: &mut Vec<IMMessage>) -> Result<()> {
        let Some(store) = self.conversations.as_ref() else {
            return Ok(());
        };
        let mut ids: Vec<_> = views
            .iter()
            .filter(|message| message.conversation_seq > 0)
            .map(|message| message.conversation_id.clone())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(());
        }
        let floors: HashMap<_, _> = store
            .get_stored_many(&ids)
            .await?
            .into_iter()
            .map(|conversation| {
                let floor = sync_visibility_floor(&conversation);
                (conversation.conversation_id, floor)
            })
            .collect();
        views.retain(|message| {
            let floor = floors.get(&message.conversation_id).copied().unwrap_or(0);
            message_visible_after_clear(message, floor)
        });
        Ok(())
    }

    pub async fn list(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        let mut views = self
            .store
            .get_by_conversation(conversation_id, before_seq, limit)
            .await?;
        let floor = self.history_visibility_floor(conversation_id).await?;
        views.retain(|message| message_visible_after_clear(message, floor));
        self.hydrate_messages_for_view(&mut views).await?;
        Ok(views)
    }

    /// Refresh the current window and probe only the next older row when supported.
    pub async fn latest_window_through(
        &self,
        conversation_id: &str,
        oldest_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        let floor = self.history_visibility_floor(conversation_id).await?;
        let mut views = self
            .store
            .get_latest_window_through(
                conversation_id,
                oldest_seq.max(floor.saturating_add(1)),
                limit,
            )
            .await?;
        views.retain(|message| message_visible_after_clear(message, floor));
        self.hydrate_messages_for_view(&mut views).await?;
        Ok(views)
    }

    /// `seq > after_seq` 的消息，按 seq 升序最多 `limit` 条（往新的方向读）。
    pub async fn list_after(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        let floor = self.history_visibility_floor(conversation_id).await?;
        let mut views = self
            .store
            .get_by_conversation_after(conversation_id, after_seq.max(floor), limit)
            .await?;
        self.hydrate_messages_for_view(&mut views).await?;
        Ok(views)
    }

    /// 按 id 批量读：客户端 id 与服务端 id 各一次批量查询，投影与 [`Self::list`] 相同。
    /// 找不到的 id 跳过。
    pub async fn get_many(
        &self,
        client_msg_ids: &[String],
        server_ids: &[String],
    ) -> Result<Vec<IMMessage>> {
        let mut views = Vec::with_capacity(client_msg_ids.len() + server_ids.len());
        if !client_msg_ids.is_empty() {
            views.extend(self.store.get_by_client_msg_ids(client_msg_ids).await?);
        }
        if !server_ids.is_empty() {
            views.extend(self.store.get_by_message_ids(server_ids).await?);
        }
        self.retain_visible_messages(&mut views).await?;
        self.hydrate_messages_for_view(&mut views).await?;
        Ok(views)
    }

    pub async fn hydrate_messages_for_view(&self, views: &mut [IMMessage]) -> Result<()> {
        self.hydrate_reactions_for_messages(views).await?;
        self.fill_sender_profiles_for_messages(views).await?;
        if let Some(read_summaries) = &self.read_summaries {
            read_summaries.decorate(views).await;
        }
        Ok(())
    }

    /// 批量投影发送者名：所有发送者的资料**单次** `get_many`，群与频道会话的成员昵称单次
    /// `member_nicknames`（另一次本地快照批量读会话行里的成员预览），按 map 回填。
    /// 取代此前的逐条查询（N+1：每条消息一次 SQLite 查询），是打开大时间线慢/超时的主因。
    ///
    /// `sender` 走人名解析链；旧字段 `sender_display_name` 只在资料里有真名字时写入资料名，
    /// 不再把 id 写进去盖掉发送时快照（`sender_name`）。
    async fn fill_sender_profiles_for_messages(&self, views: &mut [IMMessage]) -> Result<()> {
        let mut request = NameRequest::default();
        let mut group_conversation_ids: Vec<String> = Vec::new();
        for view in views.iter() {
            let kind = ConversationType::from_proto_int(view.conversation_type);
            request.person(&view.conversation_id, kind, view.sender_id());
            if member_nicknames_apply(kind)
                && !view.conversation_id.trim().is_empty()
                && !group_conversation_ids.contains(&view.conversation_id)
            {
                group_conversation_ids.push(view.conversation_id.clone());
            }
        }
        let conversations = self.conversations.as_deref();
        let book = request
            .load(
                self.profile_reader.as_ref(),
                conversations.map(|store| store as &dyn crate::domain::ConversationReader),
            )
            .await;
        let rows: HashMap<String, Conversation> = match conversations {
            Some(store) if !group_conversation_ids.is_empty() => store
                .get_stored_many(&group_conversation_ids)
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|conversation| (conversation.conversation_id.clone(), conversation))
                .collect(),
            _ => HashMap::new(),
        };
        for view in views.iter_mut() {
            let sender_id = view.sender_id().trim().to_owned();
            if real_name(&view.sender_display_name, &[&sender_id]).is_none() {
                view.sender_display_name.clear();
            }
            if let Some(profile) = book.profile(&sender_id)
                && let Some(name) = real_name(&profile.nickname, &[&sender_id])
            {
                view.sender_display_name = name.to_owned();
            }
            let row_nickname = rows
                .get(&view.conversation_id)
                .and_then(|row| {
                    row.member_preview
                        .iter()
                        .chain(row.participants.iter())
                        .find(|member| member.user_id.trim() == sender_id)
                })
                .map(|member| member.nickname.as_str())
                .unwrap_or_default();
            view.sender = book.person(
                &view.conversation_id,
                ConversationType::from_proto_int(view.conversation_type),
                &sender_id,
                row_nickname,
                &view.sender_name,
            );
        }
        Ok(())
    }

    pub async fn search(&self, keyword: &str, limit: u32) -> Result<Vec<IMMessage>> {
        self.search_by_query(&MessageSearchQuery::text(keyword, limit))
            .await
    }

    pub async fn search_in_conversation(
        &self,
        conversation_id: &str,
        keyword: &str,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.search_by_query(&MessageSearchQuery::in_conversation(
            conversation_id,
            keyword,
            limit,
        ))
        .await
    }

    pub async fn search_by_query(&self, query: &MessageSearchQuery) -> Result<Vec<IMMessage>> {
        let mut views = self.store.search_by_query(query).await?;
        self.retain_visible_messages(&mut views).await?;
        self.hydrate_messages_for_view(&mut views).await?;
        Ok(views)
    }

    async fn hydrate_reactions_for_messages(&self, views: &mut [IMMessage]) -> Result<()> {
        let mut message_ids: Vec<String> = Vec::with_capacity(views.len());
        for message in views.iter() {
            let sid = message.server_id.trim();
            if !sid.is_empty() {
                message_ids.push(sid.to_string());
            }
        }
        message_ids.sort();
        message_ids.dedup();
        if message_ids.is_empty() {
            return Ok(());
        }
        let reaction_map = self.store.list_reactions(&message_ids).await?;
        for view in views.iter_mut() {
            let sid = view.server_id.trim();
            let reactions = reaction_map.get(sid);
            if let Some(reactions) = reactions {
                view.reactions = reactions.clone();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/queries/message/message_view/tests.rs"]
mod tests;
