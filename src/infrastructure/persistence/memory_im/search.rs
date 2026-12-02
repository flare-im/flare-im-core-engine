//! Shared ranking and visibility for local message searches.

use std::borrow::Borrow;
use std::collections::HashMap;

use crate::domain::message::policy::search_projection::{
    elem_search_text, message_types_for_search,
};
use crate::domain::{
    Conversation, ConversationReader, IMMessage, MessageSearchQuery, MessageType,
    message_visible_after_clear, sync_visibility_floor,
};
use crate::error::Result;
use crate::infrastructure::protocol::wire::content::search_text_for_content_bytes;

use super::MemoryMessageStore;

pub(super) struct MessageSearch<'a> {
    query: &'a MessageSearchQuery,
    floors: &'a HashMap<String, u64>,
    conversation_id: Option<&'a str>,
    keyword: Option<String>,
    sender_id: Option<&'a str>,
    types: Vec<MessageType>,
}

impl<'a> MessageSearch<'a> {
    pub(super) fn new(query: &'a MessageSearchQuery, floors: &'a HashMap<String, u64>) -> Self {
        Self {
            query,
            floors,
            conversation_id: query.normalized_conversation_id(),
            keyword: query.normalized_keyword(),
            sender_id: query
                .sender_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty()),
            types: message_types_for_search(&query.kinds),
        }
    }

    pub(super) fn matches(&self, message: &IMMessage) -> bool {
        let floor = self
            .floors
            .get(&message.conversation_id)
            .copied()
            .unwrap_or(0);
        let time = search_time(message);
        if self
            .conversation_id
            .is_some_and(|id| message.conversation_id != id)
            || !message_visible_after_clear(message, floor)
            || (!self.query.include_recalled && message.is_recalled)
            || self.sender_id.is_some_and(|id| message.sender_id != id)
            || (!self.types.is_empty() && !self.types.contains(&message.message_type))
            || self.query.from_time.is_some_and(|from| time < from)
            || self.query.to_time.is_some_and(|to| time > to)
        {
            return false;
        }
        self.keyword.as_ref().is_none_or(|keyword| {
            message
                .content
                .as_ref()
                .and_then(elem_search_text)
                .or_else(|| search_text_for_content_bytes(&message.encoded_content))
                .or_else(|| message.text_for_storage())
                .is_some_and(|text| text.to_lowercase().contains(keyword))
                || message
                    .attributes
                    .get("contentText")
                    .is_some_and(|text| text.to_lowercase().contains(keyword))
        })
    }

    pub(super) fn limit<T: Borrow<IMMessage>>(&self, rows: &mut Vec<T>) {
        let compare = |left: &T, right: &T| {
            let (left, right) = (left.borrow(), right.borrow());
            search_time(right)
                .cmp(&search_time(left))
                .then_with(|| right.conversation_seq.cmp(&left.conversation_seq))
                .then_with(|| left.server_id.cmp(&right.server_id))
                .then_with(|| left.conversation_id.cmp(&right.conversation_id))
                .then_with(|| left.client_msg_id.cmp(&right.client_msg_id))
        };
        let limit = self.query.normalized_limit() as usize;
        if rows.len() > limit {
            rows.select_nth_unstable_by(limit, compare);
            rows.truncate(limit);
        }
        rows.sort_by(compare);
    }
}

fn search_time(message: &IMMessage) -> u64 {
    if message.created_at > 0 {
        message.created_at
    } else if message.client_created_at > 0 {
        message.client_created_at
    } else {
        message.local_state.sort_ts
    }
}

pub(super) async fn search_history_floors(
    query: &MessageSearchQuery,
    conversations: &dyn ConversationReader,
) -> Result<HashMap<String, u64>> {
    let rows = match query.normalized_conversation_id() {
        Some(id) => conversations.get_stored_many(&[id.to_owned()]).await?,
        None => conversations.list().await?,
    };
    Ok(history_floors(rows))
}

pub(super) fn history_floors(rows: Vec<Conversation>) -> HashMap<String, u64> {
    rows.into_iter()
        .filter_map(|conversation| {
            let floor = sync_visibility_floor(&conversation);
            (floor > 0).then_some((conversation.conversation_id, floor))
        })
        .collect()
}

impl MemoryMessageStore {
    pub(super) async fn search_with_history_floors(
        &self,
        query: &MessageSearchQuery,
        floors: &HashMap<String, u64>,
    ) -> Result<Vec<IMMessage>> {
        let search = MessageSearch::new(query, floors);
        let data = self.data.read().await;
        let mut rows: Vec<_> = match query.normalized_conversation_id() {
            Some(id) => data
                .conversation(id)
                .filter(|row| search.matches(row))
                .collect(),
            None => data.values().filter(|row| search.matches(row)).collect(),
        };
        search.limit(&mut rows);
        Ok(rows.into_iter().cloned().collect())
    }
}
