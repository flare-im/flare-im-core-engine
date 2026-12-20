use crate::application::commands::session::SessionOperation;
use crate::application::queries::timeline::freshness::read_checkpoint;
use crate::domain::message::port::ForwardableCards;
use crate::domain::timeline::model::{ReadResult, TimelineSyncScope};
use crate::error::CoreSdkError;
use crate::error::ErrorCode;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::application::queries::people::names::NameRequest;
use crate::domain::content::model::message_elem::{PLUGIN_MESSAGE_CARD_TYPE, QuoteElem};
use crate::domain::content::policy::preview_storage::keys;
use crate::domain::conversation::model::ConversationType;
use crate::domain::conversation::port::store::CardPreviews;
use crate::domain::session::port::CurrentUser;
use crate::domain::{Conversation, Elem, IMMessage, MessageSearchQuery, MessageStatus};
use crate::domain::{
    ConversationStore, MediaCacheStore, MessageStore, UserReader, member_nicknames_apply,
    message_visible_after_clear, real_name, sync_visibility_floor, visit_media_local_paths,
};
use crate::error::Result;

/// Conversation rows and message reads use the same local projection. Keep the
/// matching saved line when the reader's catalog has no replacement.
pub(crate) fn preview_text(
    message: &IMMessage,
    viewer: &str,
    previews: Option<&dyn CardPreviews>,
) -> Option<String> {
    if message.is_recalled || message.status == MessageStatus::Recalled {
        return Some(
            serde_json::json!({"k":"im.preview.system","a":{"ek":"message.recalled"}}).to_string(),
        );
    }
    let mut payload = message.preview_payload()?;
    if payload.k == keys::CUSTOM
        && let Some(previews) = previews
        && let Some(lines) =
            previews.localized_lines(message, viewer, payload.a.localized.is_some())
    {
        payload.a.localized = Some(lines);
    }
    serde_json::to_string(&payload).ok()
}

fn is_card(content: Option<&Elem>) -> bool {
    matches!(content, Some(Elem::Custom(custom)) if custom.r#type == PLUGIN_MESSAGE_CARD_TYPE)
}

fn visible_content(message: &IMMessage) -> Option<&Elem> {
    if message.is_recalled
        || matches!(
            message.status,
            MessageStatus::Recalled | MessageStatus::Deleted
        )
        || message
            .retention_state
            .as_ref()
            .is_some_and(crate::domain::retention_hides_content)
    {
        return None;
    }
    message.content.as_ref()
}

fn visible_content_mut(message: &mut IMMessage) -> Option<&mut Elem> {
    visible_content(message)?;
    message.content.as_mut()
}

fn quoted_card(message: &IMMessage) -> Option<&QuoteElem> {
    let Elem::Quote(quote) = visible_content(message)? else {
        return None;
    };
    (is_card(quote.quoted_content.as_deref()) && !quote.quoted_message_id.trim().is_empty())
        .then_some(quote)
}

struct CardPreviewReader {
    catalog: Arc<dyn CardPreviews>,
    user: Arc<dyn CurrentUser>,
}

pub struct MessageViewAssembler {
    store: Arc<dyn MessageStore>,
    profile_reader: Arc<dyn UserReader>,
    /// Group read summaries of the viewer's own messages (`receipt.readSummary`).
    read_summaries: Option<Arc<dyn crate::domain::conversation::port::ReadReceiptView>>,
    /// Where group member nicknames are read from when sender names are projected.
    conversations: Option<Arc<dyn ConversationStore>>,
    card_previews: Option<CardPreviewReader>,
    /// Where media items' `localPath` (this device's cached copy) is read from.
    media_cache: Option<Arc<dyn MediaCacheStore>>,
}

impl MessageViewAssembler {
    pub fn new(store: Arc<dyn MessageStore>, profile_reader: Arc<dyn UserReader>) -> Self {
        Self {
            store,
            profile_reader,
            read_summaries: None,
            conversations: None,
            card_previews: None,
            media_cache: None,
        }
    }

    /// Media items carry the path of their cached copy (`localPath`), read in one batch per read.
    pub(crate) fn with_media_cache(mut self, cache: Option<Arc<dyn MediaCacheStore>>) -> Self {
        self.media_cache = cache;
        self
    }

    pub(crate) fn with_card_previews(
        mut self,
        catalog: Arc<dyn CardPreviews>,
        user: Arc<dyn CurrentUser>,
    ) -> Self {
        self.card_previews = Some(CardPreviewReader { catalog, user });
        self
    }

    /// Sender names in group and channel timelines use the members' nicknames, read in
    /// one batch from `conversations`.
    pub(crate) fn with_member_names(mut self, conversations: Arc<dyn ConversationStore>) -> Self {
        self.conversations = Some(conversations);
        self
    }

    /// Queries attach the cached group read summary of the viewer's own messages.
    pub(crate) fn with_read_summaries(
        mut self,
        read_summaries: Arc<dyn crate::domain::conversation::port::ReadReceiptView>,
    ) -> Self {
        self.read_summaries = Some(read_summaries);
        self
    }

    pub async fn get(&self, message_id: &str) -> Result<Option<IMMessage>> {
        self.project_message(self.find_by_id(message_id).await?, true)
            .await
    }

    pub(crate) async fn get_raw(&self, message_id: &str) -> Result<Option<IMMessage>> {
        self.project_message(self.find_by_id(message_id).await?, false)
            .await
    }

    pub async fn get_by_key(&self, key: &crate::domain::MessageKey) -> Result<Option<IMMessage>> {
        self.project_message(self.store.get_by_message_key(key).await?, false)
            .await
    }

    async fn find_by_id(&self, message_id: &str) -> Result<Option<IMMessage>> {
        crate::domain::MessageLocatorService
            .find_by_any_id(self.store.as_ref(), message_id)
            .await
    }

    async fn project_message(
        &self,
        message: Option<IMMessage>,
        include_sender: bool,
    ) -> Result<Option<IMMessage>> {
        let Some(mut message) = message else {
            return Ok(None);
        };
        let floor = self
            .history_visibility_floor(&message.conversation_id)
            .await?;
        if message.is_sync_skip() || !message_visible_after_clear(&message, floor) {
            return Ok(None);
        }
        let view = std::slice::from_mut(&mut message);
        if include_sender {
            self.fill_sender_profiles_for_messages(view).await?;
        }
        self.hydrate_message_details(view).await?;
        Ok(Some(message))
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
        views.retain(|message| !message.is_sync_skip());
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

    /// 已缓存的跳过行也可能是窗口下方唯一的探测行。沿原方向从已读序号继续，补足可见行。
    async fn visible_page<F: Future<Output = Result<Vec<IMMessage>>>>(
        &self,
        floor: u64,
        limit: u32,
        read: impl Fn(Option<u64>) -> F,
    ) -> Result<Vec<IMMessage>> {
        let mut views = read(None).await?;
        let mut cursor = 0;
        while let Some(last) = views.last() {
            let next = last.conversation_seq;
            let count = views.len();
            views.retain(|message| !message.is_sync_skip());
            if views.len() == count || views.len() >= limit as usize || next == 0 || next == cursor
            {
                break;
            }
            cursor = next;
            views.extend(read(Some(cursor)).await?);
        }
        views.truncate(limit as usize);
        views.retain(|message| message_visible_after_clear(message, floor));
        self.hydrate_messages_for_view(&mut views).await?;
        Ok(views)
    }

    pub async fn list(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        let floor = self.history_visibility_floor(conversation_id).await?;
        self.visible_page(floor, limit, |cursor| {
            self.store
                .get_by_conversation(conversation_id, cursor.unwrap_or(before_seq), limit)
        })
        .await
    }

    /// 发送失败的本机行（[`IMMessage::is_local_unsent_for_timeline`]），投影与 [`Self::list`] 相同。
    pub async fn local_unsent(&self, conversation_id: &str) -> Result<Vec<IMMessage>> {
        let floor = self.history_visibility_floor(conversation_id).await?;
        let mut views = self.store.get_local_unsent(conversation_id).await?;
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
        let oldest = oldest_seq.max(floor.saturating_add(1));
        self.visible_page(floor, limit, |cursor| match cursor {
            None => self
                .store
                .get_latest_window_through(conversation_id, oldest, limit),
            Some(before) => self
                .store
                .get_by_conversation(conversation_id, before, limit),
        })
        .await
    }

    /// `seq > after_seq` 的消息，按 seq 升序最多 `limit` 条（往新的方向读）。
    pub async fn list_after(
        &self,
        conversation_id: &str,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        let floor = self.history_visibility_floor(conversation_id).await?;
        self.visible_page(floor, limit, |cursor| {
            self.store.get_by_conversation_after(
                conversation_id,
                cursor.unwrap_or(after_seq.max(floor)),
                limit,
            )
        })
        .await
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
        self.fill_sender_profiles_for_messages(views).await?;
        self.hydrate_message_details(views).await?;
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
            let kind = view.conversation_type;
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
            if let Some(profile) = book.profile(&sender_id) {
                if let Some(name) = real_name(&profile.nickname, &[&sender_id]) {
                    view.sender_display_name = name.to_owned();
                }
                // Senders send no avatar snapshot, so the cached profile is the only source.
                if !profile.avatar_url.trim().is_empty() {
                    view.sender_avatar = profile.avatar_url.clone();
                }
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
                view.conversation_type,
                &sender_id,
                row_nickname,
                &view.sender_name,
            );
        }
        Ok(())
    }

    pub async fn search_by_query(&self, query: &MessageSearchQuery) -> Result<Vec<IMMessage>> {
        let mut views = self.store.search_by_query(query).await?;
        self.retain_visible_messages(&mut views).await?;
        self.hydrate_messages_for_view(&mut views).await?;
        Ok(views)
    }

    async fn hydrate_message_details(&self, views: &mut [IMMessage]) -> Result<()> {
        self.hydrate_card_previews(views).await;
        for content in views.iter_mut().filter_map(visible_content_mut) {
            crate::domain::media::fill_picture_placeholders(content);
        }
        self.hydrate_local_media(views).await;
        self.hydrate_reactions_for_messages(views).await
    }

    /// Fills each visible media item's `localPath` and each message's `sender_avatar_local_path`
    /// from the media cache (one lookup for the whole read), so media and sender avatars already
    /// on this device show from the row itself. A failed lookup leaves the rows without paths;
    /// the window prefetch fills them later.
    async fn hydrate_local_media(&self, views: &mut [IMMessage]) {
        let Some(cache) = &self.media_cache else {
            return;
        };
        let mut ids = Vec::new();
        for view in views.iter_mut() {
            view.sender_avatar_local_path = None;
            let avatar = view.sender_avatar.trim();
            if !avatar.is_empty() {
                ids.push(avatar.to_owned());
            }
            if let Some(content) = visible_content_mut(view) {
                visit_media_local_paths(content, &mut |id, _| {
                    if !id.trim().is_empty() {
                        ids.push(id.to_owned());
                    }
                });
            }
        }
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return;
        }
        let lookup = ids.iter().map(String::as_str).collect::<Vec<_>>();
        let paths = match cache.cached_file_paths(&lookup).await {
            Ok(paths) => paths,
            Err(error) => {
                tracing::warn!(%error, "reading cached media paths failed");
                return;
            }
        };
        for view in views.iter_mut() {
            let avatar = view.sender_avatar.trim();
            if !avatar.is_empty() {
                view.sender_avatar_local_path = paths.get(avatar).cloned();
            }
            if let Some(content) = visible_content_mut(view) {
                visit_media_local_paths(content, &mut |id, local_path| {
                    *local_path = paths.get(id).cloned();
                });
            }
        }
    }

    async fn hydrate_card_previews(&self, views: &mut [IMMessage]) {
        let Some(reader) = &self.card_previews else {
            return;
        };
        if !views
            .iter()
            .any(|m| is_card(visible_content(m)) || quoted_card(m).is_some())
        {
            return;
        }
        let viewer = reader.user.current_user_id().await;
        let project = |card: &mut IMMessage| {
            if is_card(visible_content(card))
                && let Some(token) =
                    preview_text(card, viewer.trim(), Some(reader.catalog.as_ref()))
            {
                card.text_preview = token;
            }
        };
        views.iter_mut().for_each(project);

        // A quote carries the sender's line on the wire. Prefer the reader's own
        // visible original, batching only card ids not already in this window.
        let mut missing: HashSet<_> = views
            .iter()
            .filter_map(quoted_card)
            .map(|quote| quote.quoted_message_id.clone())
            .collect();
        if missing.is_empty() {
            return;
        }
        for m in views.iter() {
            missing.remove(&m.server_id);
        }
        let mut extra = self.read_quoted_cards(missing).await;
        extra.iter_mut().for_each(project);
        let cards: HashMap<_, _> = views
            .iter()
            .chain(&extra)
            .filter(|m| is_card(visible_content(m)))
            .map(|m| (m.server_id.as_str(), m))
            .collect();
        let previews: Vec<_> = views
            .iter()
            .enumerate()
            .filter_map(|(index, message)| {
                let quote = quoted_card(message)?;
                let card = cards.get(quote.quoted_message_id.as_str())?;
                (card.conversation_id == message.conversation_id
                    && (quote.quoted_sender_id.is_empty()
                        || quote.quoted_sender_id == card.sender_id))
                    .then(|| (index, card.text_preview.clone()))
            })
            .collect();
        for (index, preview) in previews {
            views[index].quote_preview = Some(preview);
        }
    }

    async fn read_quoted_cards(&self, ids: HashSet<String>) -> Vec<IMMessage> {
        if ids.is_empty() {
            return Vec::new();
        }
        let ids = ids.into_iter().collect::<Vec<_>>();
        let Ok(mut messages) = self.store.get_by_message_ids(&ids).await else {
            return Vec::new();
        };
        if self.retain_visible_messages(&mut messages).await.is_err() {
            return Vec::new();
        }
        messages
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

#[derive(Clone)]
pub(crate) struct MessageQueries {
    pub(super) view_assembler: Arc<MessageViewAssembler>,
    pub(super) session_guard: SessionOperation,
    cursors: Arc<dyn crate::domain::SyncCursorReader>,
    pub(super) plugin_cards: Option<Arc<dyn ForwardableCards>>,
}

impl MessageQueries {
    pub(crate) fn new(
        view_assembler: Arc<MessageViewAssembler>,
        session_guard: SessionOperation,
        cursors: Arc<dyn crate::domain::SyncCursorReader>,
    ) -> Self {
        Self {
            view_assembler,
            session_guard,
            cursors,
            plugin_cards: None,
        }
    }

    pub(crate) fn with_session(mut self, session: SessionOperation) -> Self {
        self.session_guard = session;
        self
    }

    pub(crate) fn with_plugin_cards(mut self, capability: Arc<dyn ForwardableCards>) -> Self {
        self.plugin_cards = Some(capability);
        self
    }

    async fn read_in_conversation<T>(
        &self,
        conversation_id: &str,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<ReadResult<T>> {
        self.session_guard
            .run_with_user(|user_id| async move {
                let freshness = read_checkpoint(
                    self.cursors.as_ref(),
                    user_id.as_deref(),
                    TimelineSyncScope::Conversation(conversation_id),
                )
                .await?;
                Ok(ReadResult {
                    value: operation.await?,
                    freshness,
                })
            })
            .await
    }

    async fn read_by_id(
        &self,
        message_id: &str,
        include_sender: bool,
    ) -> Result<ReadResult<Option<IMMessage>>> {
        self.session_guard
            .run_with_user(|user_id| async move {
                let assembler = &self.view_assembler;
                let Some(message) = assembler.find_by_id(message_id).await? else {
                    return Ok(ReadResult {
                        value: None,
                        freshness: Default::default(),
                    });
                };
                let freshness = read_checkpoint(
                    self.cursors.as_ref(),
                    user_id.as_deref(),
                    TimelineSyncScope::Conversation(&message.conversation_id),
                )
                .await?;
                if freshness == Default::default() {
                    let value = assembler
                        .project_message(Some(message), include_sender)
                        .await?;
                    return Ok(ReadResult { value, freshness });
                }

                // The first row resolves the scope. Read the row after the checkpoint so
                // a concurrent sync cannot give a pre-sync row a post-sync version.
                let current = assembler.find_by_id(message_id).await?;
                let same_scope = current
                    .as_ref()
                    .is_some_and(|row| row.conversation_id == message.conversation_id);
                let value = assembler.project_message(current, include_sender).await?;
                let freshness = if same_scope && value.is_some() {
                    freshness
                } else {
                    Default::default()
                };
                Ok(ReadResult { value, freshness })
            })
            .await
    }

    pub(crate) async fn get(&self, message_id: &str) -> Result<ReadResult<Option<IMMessage>>> {
        self.read_by_id(message_id, true).await
    }

    pub(crate) async fn get_by_key(
        &self,
        key: crate::domain::MessageKey,
    ) -> Result<ReadResult<Option<IMMessage>>> {
        if [&key.conversation_id, &key.sender_id, &key.client_msg_id]
            .iter()
            .any(|id| id.trim().is_empty())
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete message key",
            ));
        }
        self.read_in_conversation(&key.conversation_id, self.view_assembler.get_by_key(&key))
            .await
    }

    pub(crate) async fn get_raw(&self, message_id: &str) -> Result<ReadResult<Option<IMMessage>>> {
        self.read_by_id(message_id, false).await
    }

    /// `before_seq == 0` reads the latest page. Other values read older local rows.
    pub(crate) async fn list(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<ReadResult<Vec<IMMessage>>> {
        self.read_in_conversation(
            conversation_id,
            self.view_assembler.list(conversation_id, before_seq, limit),
        )
        .await
    }

    pub(crate) async fn search_by_query(
        &self,
        query: &MessageSearchQuery,
    ) -> Result<ReadResult<Vec<IMMessage>>> {
        let search = self.view_assembler.search_by_query(query);
        if let Some(conversation_id) = query.normalized_conversation_id() {
            return self.read_in_conversation(conversation_id, search).await;
        }
        self.session_guard
            .run(async {
                Ok(ReadResult {
                    value: search.await?,
                    freshness: Default::default(),
                })
            })
            .await
    }
}
