use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::application::queries::message::message_view::preview_text;
use crate::application::queries::people::names::{NameBook, NameRequest};
use crate::domain::MediaCacheStore;
use crate::domain::conversation::ConversationUnreadState;
use crate::domain::conversation::model::{ConversationType, ConversationView};
use crate::domain::conversation::port::store::CardPreviews;
use crate::domain::session::port::CurrentUser;
use crate::domain::{Conversation, ConversationListQuery, notify_all};
use crate::domain::{ConversationReader, MessageReader, UserReader, real_name};
use crate::error::Result;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum ConversationSourceKind {
    Conversation,
    Channel,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ConversationListIdentity {
    business_type: String,
    conversation_type: String,
    source_kind: ConversationSourceKind,
    source_id: String,
}

impl ConversationListIdentity {
    fn from_summary(conversation: &Conversation) -> Self {
        let conversation_id = conversation.conversation_id.trim();
        let channel_id = conversation.channel_id.trim();
        let use_channel = match conversation.conversation_type {
            ConversationType::Single => !channel_id.is_empty() && channel_id != conversation_id,
            ConversationType::Group => !channel_id.is_empty(),
            _ => false,
        };

        Self {
            business_type: conversation.business_type.trim().to_string(),
            conversation_type: conversation.conversation_type.as_str().to_string(),
            source_kind: if use_channel {
                ConversationSourceKind::Channel
            } else {
                ConversationSourceKind::Conversation
            },
            source_id: if use_channel {
                channel_id.to_string()
            } else {
                conversation_id.to_string()
            },
        }
    }
}

/// Collapse duplicate summaries for list presentation only. The selected
/// conversation ID remains a real persisted ID for open/read/write calls, and
/// the store is never modified by this projection.
fn deduplicate_conversation_summaries(summaries: Vec<Conversation>) -> Vec<Conversation> {
    let mut positions = HashMap::with_capacity(summaries.len());
    let mut groups: Vec<Vec<Conversation>> = Vec::new();

    for summary in summaries {
        let identity = ConversationListIdentity::from_summary(&summary);
        let index = match positions.get(&identity) {
            Some(index) => *index,
            None => {
                let index = groups.len();
                positions.insert(identity, index);
                groups.push(Vec::new());
                index
            }
        };
        groups[index].push(summary);
    }

    groups.into_iter().map(merge_conversation_group).collect()
}

fn summary_activity(conversation: &Conversation) -> u64 {
    conversation
        .last_message_at
        .unwrap_or(conversation.updated_at)
}

fn has_message_summary(conversation: &Conversation) -> bool {
    conversation.last_message.is_some()
        || conversation
            .last_message_id
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        || conversation
            .last_message_preview
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        || conversation.last_message_at.is_some_and(|value| value > 0)
}

fn nonempty(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.trim().is_empty())
}

fn merge_conversation_group(group: Vec<Conversation>) -> Conversation {
    let mut primary_index = 0;
    for index in 1..group.len() {
        let candidate = &group[index];
        let primary = &group[primary_index];
        if candidate.max_seq > primary.max_seq
            || (candidate.max_seq == primary.max_seq
                && summary_activity(candidate) > summary_activity(primary))
        {
            primary_index = index;
        }
    }

    let mut merged = group[primary_index].clone();
    let mut latest_message_index = None;
    let mut latest_draft_index = None;

    for (index, conversation) in group.iter().enumerate() {
        if has_message_summary(conversation)
            && latest_message_index.is_none_or(|current| {
                summary_activity(conversation) > summary_activity(&group[current])
            })
        {
            latest_message_index = Some(index);
        }
        if nonempty(conversation.draft.as_deref())
            && latest_draft_index.is_none_or(|current| {
                summary_activity(conversation) > summary_activity(&group[current])
            })
        {
            latest_draft_index = Some(index);
        }

        merged.max_seq = merged.max_seq.max(conversation.max_seq);
        merged.peer_read_seq = merged.peer_read_seq.max(conversation.peer_read_seq);
        merged.unread_count = merged.unread_count.max(conversation.unread_count);
        merged.last_read_seq = merged.last_read_seq.max(conversation.last_read_seq);
        merged.visible_after_seq = merged.visible_after_seq.max(conversation.visible_after_seq);
        merged.members_count = merged.members_count.max(conversation.members_count);
        merged.mention_count = merged.mention_count.max(conversation.mention_count);
        merged.mention_me |= conversation.mention_me;
        merged.is_pinned |= conversation.is_pinned;
        merged.is_muted |= conversation.is_muted;
        merged.is_archived &= conversation.is_archived;
        merged.updated_at = merged.updated_at.max(conversation.updated_at);
        merged.version = merged.version.max(conversation.version);
        if conversation.participant_version > merged.participant_version
            || (merged.participants.is_empty() && !conversation.participants.is_empty())
        {
            merged.participant_version = conversation.participant_version;
            merged.participants = conversation.participants.clone();
        }
        merged.updated_at_ts = match (merged.updated_at_ts, conversation.updated_at_ts) {
            (Some(current), Some(candidate)) => Some(current.max(candidate)),
            (None, candidate) => candidate,
            (current, None) => current,
        };

        if merged.display_name.trim().is_empty() && !conversation.display_name.trim().is_empty() {
            merged.display_name = conversation.display_name.clone();
        }
        if merged.avatar_url.trim().is_empty() && !conversation.avatar_url.trim().is_empty() {
            merged.avatar_url = conversation.avatar_url.clone();
        }
        if merged.channel_id.trim().is_empty() && !conversation.channel_id.trim().is_empty() {
            merged.channel_id = conversation.channel_id.clone();
        }
        if !nonempty(merged.account.remark.as_deref())
            && nonempty(conversation.account.remark.as_deref())
        {
            merged.account.remark = conversation.account.remark.clone();
        }
        if !nonempty(merged.description.as_deref()) && nonempty(conversation.description.as_deref())
        {
            merged.description = conversation.description.clone();
        }
        if !nonempty(merged.badge.as_deref()) && nonempty(conversation.badge.as_deref()) {
            merged.badge = conversation.badge.clone();
        }
        if !nonempty(merged.account.role.as_deref())
            && nonempty(conversation.account.role.as_deref())
        {
            merged.account.role = conversation.account.role.clone();
        }
        if merged.member_preview.is_empty() && !conversation.member_preview.is_empty() {
            merged.member_preview = conversation.member_preview.clone();
        }
    }

    if let Some(index) = latest_message_index {
        let latest = &group[index];
        merged.last_message_id = latest.last_message_id.clone();
        merged.last_sender_id = latest.last_sender_id.clone();
        merged.last_message_at = latest.last_message_at;
        merged.last_message_preview = latest.last_message_preview.clone();
        merged.last_message = latest.last_message.clone();
        merged.last_sender_nickname = latest.last_sender_nickname.clone();
        merged.last_sender_avatar_url = latest.last_sender_avatar_url.clone();
    }
    if !nonempty(merged.draft.as_deref()) {
        merged.draft = latest_draft_index.and_then(|index| group[index].draft.clone());
    }

    merged
}

pub struct ConversationViewAssembler {
    store: Arc<dyn ConversationReader>,
    profile_reader: Arc<dyn UserReader>,
    current_user_id: Option<Arc<dyn CurrentUser>>,
    message_reader: Option<Arc<dyn MessageReader>>,
    card_previews: Option<Arc<dyn CardPreviews>>,
    media_cache: Option<Arc<dyn MediaCacheStore>>,
}

impl ConversationViewAssembler {
    pub fn new(store: Arc<dyn ConversationReader>, profile_reader: Arc<dyn UserReader>) -> Self {
        Self {
            store,
            profile_reader,
            current_user_id: None,
            message_reader: None,
            card_previews: None,
            media_cache: None,
        }
    }

    /// The signed-in user, so unnamed groups are titled by the other members and a
    /// single chat finds its peer in the member preview.
    pub fn with_current_user(mut self, current_user_id: Arc<dyn CurrentUser>) -> Self {
        self.current_user_id = Some(current_user_id);
        self
    }

    pub fn with_message_reader(mut self, reader: Arc<dyn MessageReader>) -> Self {
        self.message_reader = Some(reader);
        self
    }

    pub(crate) fn with_card_previews(mut self, previews: Arc<dyn CardPreviews>) -> Self {
        self.card_previews = Some(previews);
        self
    }

    /// The media cache, so each read carries the cached copy of the conversation's avatar.
    pub(crate) fn with_media_cache(mut self, cache: Option<Arc<dyn MediaCacheStore>>) -> Self {
        self.media_cache = cache;
        self
    }

    /// Fills `avatar_local_path` from the cache with one lookup for all rows. The cache holds an
    /// address only after it passed the public-address rule, so any other URL finds nothing.
    async fn hydrate_avatar_paths(&self, views: &mut [ConversationView]) {
        let Some(cache) = &self.media_cache else {
            return;
        };
        let mut urls = views
            .iter()
            .map(|view| view.avatar_url.trim())
            .filter(|url| !url.is_empty())
            .collect::<Vec<_>>();
        urls.sort_unstable();
        urls.dedup();
        if urls.is_empty() {
            return;
        }
        let paths = match cache.cached_file_paths(&urls).await {
            Ok(paths) => paths,
            Err(error) => {
                tracing::warn!(%error, "reading cached avatar paths failed");
                return;
            }
        };
        for view in views {
            view.avatar_local_path = paths.get(view.avatar_url.trim()).cloned();
        }
    }

    async fn hydrate_message_previews(&self, conversations: &mut [Conversation], viewer: &str) {
        let Some(reader) = &self.message_reader else {
            return;
        };
        let ids = conversations
            .iter()
            .filter_map(|c| c.last_message_id.clone())
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return;
        }
        let Ok(mut messages) = reader.get_by_message_ids(&ids).await else {
            return;
        };
        let known = messages
            .iter()
            .flat_map(|m| [&m.server_id, &m.client_msg_id])
            .collect::<HashSet<_>>();
        let missing = ids
            .iter()
            .filter(|id| !known.contains(id))
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty()
            && let Ok(pending) = reader.get_by_client_msg_ids(&missing).await
        {
            messages.extend(pending);
        }
        let mut by_id = HashMap::new();
        for message in &messages {
            if !message.server_id.is_empty() {
                by_id.insert(message.server_id.as_str(), message);
            }
            if !message.client_msg_id.is_empty() {
                by_id.insert(message.client_msg_id.as_str(), message);
            }
        }
        for conversation in conversations {
            let Some(message) = conversation
                .last_message_id
                .as_deref()
                .and_then(|id| by_id.get(id))
            else {
                continue;
            };
            if message.conversation_id != conversation.conversation_id {
                continue;
            }
            // The summary owns ordering and read watermarks; the materialized message owns edits and recall.
            // Project only the referenced message, without writing an older summary over concurrent arrivals.
            let preview = preview_text(message, viewer, self.card_previews.as_deref());
            conversation.last_message_preview = preview.clone();
            conversation.last_sender_id = Some(message.sender_id.clone());
            conversation.last_message = Some(
                crate::domain::content::model::message_elem::MessagePreviewElem {
                    message_id: conversation.last_message_id.clone().unwrap_or_default(),
                    sender_id: message.sender_id.clone(),
                    r#type: message.message_type,
                    text: preview.unwrap_or_default(),
                    time: message.display_time_ms(),
                },
            );
        }
    }

    async fn current_user_id(&self) -> String {
        match &self.current_user_id {
            Some(store) => store.current_user_id().await.trim().to_owned(),
            None => String::new(),
        }
    }

    pub async fn hydrate_conversation(&self, conversation: Conversation) -> ConversationView {
        self.hydrate_conversations(vec![conversation])
            .await
            .pop()
            .unwrap_or_default()
    }

    /// Projects names onto `conversations`: the profiles of every peer, last sender and
    /// previewed member are read with one `get_many`, the member nicknames with one
    /// `member_nicknames`, whatever the number of conversations. Also projects the user's
    /// large-group notification choice (`notify_all`) out of the stored settings.
    pub async fn hydrate_conversations(
        &self,
        mut conversations: Vec<Conversation>,
    ) -> Vec<ConversationView> {
        for conversation in conversations.iter_mut() {
            conversation.normalize_channel_id_for_wire();
        }
        let me = self.current_user_id().await;
        self.hydrate_message_previews(&mut conversations, &me).await;
        let mut request = NameRequest::default();
        for conversation in &conversations {
            request.conversation(conversation, &me);
        }
        let book = request
            .load(self.profile_reader.as_ref(), Some(self.store.as_ref()))
            .await;
        let mut views = conversations
            .into_iter()
            .map(|mut conversation| {
                project_legacy_last_sender(&mut conversation, &book);
                let notify_all = notify_all(&conversation);
                let unread_state = ConversationUnreadState::of(&conversation);
                let mut view = book.project_conversation(conversation, &me);
                view.notify_all = notify_all;
                view.unread_state = unread_state;
                view
            })
            .collect::<Vec<_>>();
        self.hydrate_avatar_paths(&mut views).await;
        views
    }

    pub async fn list(&self, include_archived: bool) -> Result<Vec<ConversationView>> {
        self.list_by_query(&ConversationListQuery {
            include_archived,
            ..ConversationListQuery::default()
        })
        .await
    }

    pub async fn list_by_query(
        &self,
        query: &ConversationListQuery,
    ) -> Result<Vec<ConversationView>> {
        let summaries = self.list_summaries_by_query(query).await?;
        Ok(self.hydrate_conversations(summaries).await)
    }

    pub async fn list_summaries_by_query(
        &self,
        query: &ConversationListQuery,
    ) -> Result<Vec<Conversation>> {
        let mut summaries = self.store.list_by_query(query).await?;
        if let Some(cursor) = query
            .cursor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(cursor_index) = summaries
                .iter()
                .position(|conversation| conversation.conversation_id == cursor)
        {
            // A cursor may reference a duplicate whose representative is
            // different from the one selected for display. Mark every
            // identity through the cursor as already emitted so a hidden
            // duplicate cannot reappear on the next page.
            let emitted_identities: HashSet<_> = summaries[..=cursor_index]
                .iter()
                .map(ConversationListIdentity::from_summary)
                .collect();
            summaries = summaries
                .into_iter()
                .enumerate()
                .filter(|(index, conversation)| {
                    *index > cursor_index
                        && !emitted_identities
                            .contains(&ConversationListIdentity::from_summary(conversation))
                })
                .map(|(_, conversation)| conversation)
                .collect();
        }
        let mut list = deduplicate_conversation_summaries(summaries);
        if let Some(limit) = query.normalized_limit() {
            list.truncate(limit as usize);
        }
        Ok(list)
    }

    pub async fn get(&self, conversation_id: &str) -> Result<Option<ConversationView>> {
        let conversation = self.store.get(conversation_id).await?;
        let Some(conversation) = conversation else {
            return Ok(None);
        };
        Ok(Some(self.hydrate_conversation(conversation).await))
    }

    pub async fn get_multiple(&self, conversation_ids: &[String]) -> Result<Vec<ConversationView>> {
        let mut out = Vec::with_capacity(conversation_ids.len());
        for conversation_id in conversation_ids {
            if let Some(conversation) = self.store.get(conversation_id).await? {
                out.push(conversation);
            }
        }
        Ok(self.hydrate_conversations(out).await)
    }

    pub async fn list_paginated(
        &self,
        cursor: Option<&str>,
        limit: Option<u32>,
        include_archived: bool,
    ) -> Result<Vec<ConversationView>> {
        self.list_by_query(&ConversationListQuery {
            include_archived,
            cursor: cursor.map(str::to_string),
            limit,
            ..ConversationListQuery::default()
        })
        .await
    }

    pub async fn list_raw(&self) -> Result<Vec<Conversation>> {
        self.store.list().await
    }
}

/// The legacy `last_sender_nickname` and the last sender's avatar. The column holds a
/// real name or nothing: the cached profile name when it is a name, else what the row
/// already holds, and never the sender's id. Lists title the last sender by `last_sender`.
fn project_legacy_last_sender(conversation: &mut Conversation, book: &NameBook) {
    let Some(sender_id) = conversation
        .last_message()
        .map(|last| last.sender_id.trim().to_owned())
        .filter(|id| !id.is_empty())
    else {
        return;
    };
    if real_name(&conversation.last_sender_nickname, &[&sender_id]).is_none() {
        conversation.last_sender_nickname.clear();
    }
    let Some(profile) = book.profile(&sender_id) else {
        return;
    };
    let nickname = real_name(&profile.nickname, &[&sender_id])
        .map(str::to_owned)
        .unwrap_or_else(|| conversation.last_sender_nickname.clone());
    let avatar_url = profile.avatar_url.clone();
    *conversation = std::mem::take(conversation).with_last_sender(nickname, avatar_url);
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/queries/conversation/conversation_view/tests.rs"]
mod tests;
