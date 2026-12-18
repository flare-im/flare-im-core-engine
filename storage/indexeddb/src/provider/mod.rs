//! WASM store provider: memory hot path + optional JS IndexedDB persistence.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use flare_im_core_engine::Result;
use flare_im_core_engine::model::Conversation;
use flare_im_core_engine::model::IMMessage;
use flare_im_core_engine::model::MessagePreviewElem;
use flare_im_core_engine::model::message::ReactionEntry;
use flare_im_core_engine::plugin::platform::state::SharedState;
use flare_im_core_engine::plugin::platform::ui::PluginMessageState;
use flare_im_core_engine::storage::cache::{
    ConversationCache, MessageCache, OutgoingCache, OutgoingPersistence, StorageCache,
    in_memory_cache, timeline_coverage_for,
};
use flare_im_core_engine::storage::{
    ConversationReader, ConversationWriter, EditApplyResult, MemberKey, MessageReader,
    MessageRetentionPolicy, MessageRetentionState, MessageStore, MessageWriter,
    OperationApplyResult, ParticipantDisplaySnapshot, PendingSendReader, PendingSendVo,
    PendingSendWriter, SyncCursorReader, SyncCursorWriter, TimelineCoverageStore,
    stored_name_is_an_id,
};
use flare_im_core_engine::storage::{StoreProvider, SyncCursorStore, in_memory_im_provider};

#[cfg(test)]
use super::host::StorageHost;
use super::host::{
    self, MessageRead, StorageAccount, delete_conversation, delete_message, delete_pending_send,
    load_snapshot, loads_messages_on_demand, persist_conversation, persist_cursor, persist_message,
    persist_messages, persist_pending_send, read_messages,
};

mod conversations;
mod media_cache;
mod messages;
mod search;

fn spawn_persist<F>(future: F)
where
    F: std::future::Future<Output = ()> + 'static,
{
    wasm_bindgen_futures::spawn_local(future);
}

// A JS transaction may outlive its Rust awaiter. A new account snapshot
// must wait for submitted writes, including those from a retired login.
pub(crate) fn account_writes(scope: &str) -> Arc<tokio::sync::Semaphore> {
    thread_local! {
        static WRITES: std::cell::RefCell<HashMap<String, std::sync::Weak<tokio::sync::Semaphore>>> =
            std::cell::RefCell::new(HashMap::new());
    }
    WRITES.with(|slots| {
        let mut slots = slots.borrow_mut();
        slots.retain(|_, slot| slot.strong_count() > 0);
        if let Some(active) = slots.get(scope).and_then(std::sync::Weak::upgrade) {
            return active;
        }
        let active = Arc::new(tokio::sync::Semaphore::new(1));
        slots.insert(scope.to_owned(), Arc::downgrade(&active));
        active
    })
}

async fn reserve_write(
    writes: &Arc<tokio::sync::Semaphore>,
) -> Result<Arc<tokio::sync::OwnedSemaphorePermit>> {
    writes
        .clone()
        .acquire_owned()
        .await
        .map(Arc::new)
        .map_err(|_| flare_im_core_engine::CoreSdkError::system("storage closed"))
}

fn await_storage_write<T, F>(
    write: F,
    ownership: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
) -> impl std::future::Future<Output = Result<T>> + Send
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T>> + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    spawn_persist(async move {
        // The host write owns serialization even if its caller is cancelled.
        let _ownership = ownership;
        let _ = tx.send(write.await);
    });
    async move {
        rx.await.map_err(|_| {
            flare_im_core_engine::CoreSdkError::system("storage persistence cancelled")
        })?
    }
}

fn persist_conversation_now(
    account: &StorageAccount,
    conversation: Conversation,
    ownership: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
) -> impl std::future::Future<Output = Result<()>> + Send {
    let account = account.to_owned();
    await_storage_write(
        async move { persist_conversation(&account, &conversation).await },
        ownership,
    )
}

struct PersistingMessageStore {
    account: StorageAccount,
    inner: Arc<dyn MessageCache>,
    conversations: Arc<dyn ConversationCache>,
    writes: Arc<tokio::sync::Semaphore>,
}

const PERSISTED_MESSAGE_CACHE_LIMIT: usize = 2_048;

async fn prune_message_cache(
    account: &StorageAccount,
    messages: &dyn MessageCache,
    confirmed_ids: &[String],
) {
    if loads_messages_on_demand(account) {
        messages
            .prune_persisted_messages(confirmed_ids, PERSISTED_MESSAGE_CACHE_LIMIT)
            .await;
    }
}

struct PersistingConversationStore {
    account: StorageAccount,
    inner: Arc<dyn ConversationCache>,
    messages: Arc<dyn MessageCache>,
    timeline_coverage: Arc<dyn TimelineCoverageStore>,
    writes: Arc<tokio::sync::Semaphore>,
}

struct PersistingSyncCursorStore {
    account: StorageAccount,
    inner: Arc<dyn SyncCursorStore>,
    writes: Arc<tokio::sync::Semaphore>,
}

struct PersistingPendingSendStore {
    account: StorageAccount,
    inner_reader: Arc<dyn PendingSendReader>,
    inner_writer: Arc<dyn PendingSendWriter>,
    writes: Arc<tokio::sync::Semaphore>,
}

async fn restore_message_rows(
    account: &StorageAccount,
    store: &Arc<dyn MessageCache>,
    query: MessageRead,
) -> Result<()> {
    if !loads_messages_on_demand(account) {
        return Ok(());
    }
    // The caller holds the store permit while the WASM thread reads from the host.
    let account = account.to_owned();
    let rows =
        await_storage_write(async move { read_messages(&account, query).await }, None).await?;
    store.restore_missing_messages(rows).await;
    Ok(())
}

impl PersistingMessageStore {
    async fn finish_read<T>(&self, result: Result<T>) -> Result<T> {
        prune_message_cache(&self.account, self.inner.as_ref(), &[]).await;
        result
    }

    fn new(
        account: StorageAccount,
        inner: Arc<dyn MessageCache>,
        conversations: Arc<dyn ConversationCache>,
        writes: Arc<tokio::sync::Semaphore>,
    ) -> Self {
        Self {
            account,
            inner,
            conversations,
            writes,
        }
    }

    async fn get_by_any_message_id(&self, message_id: &str) -> Result<Option<IMMessage>> {
        if let Some(message) = self.inner.get(message_id).await? {
            return Ok(Some(message));
        }
        self.inner.get_by_client_msg_id(message_id).await
    }

    async fn reserve_write(&self) -> Result<Arc<tokio::sync::OwnedSemaphorePermit>> {
        reserve_write(&self.writes).await
    }

    async fn restore_ids(&self, ids: Vec<String>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        restore_message_rows(&self.account, &self.inner, MessageRead::Ids { ids }).await
    }

    async fn restore_id(&self, id: &str) -> Result<()> {
        if !loads_messages_on_demand(&self.account) || id.is_empty() {
            return Ok(());
        }
        self.restore_ids(vec![id.to_owned()]).await
    }

    async fn restore_mutation_target(&self, id: &str) -> Result<()> {
        if loads_messages_on_demand(&self.account)
            && !self
                .inner
                .get(id)
                .await?
                .is_some_and(|row| row.server_id == id)
        {
            self.restore_id(id).await?;
        }
        Ok(())
    }

    async fn restore_window(
        &self,
        conversation_id: &str,
        before_seq: Option<u64>,
        after_seq: Option<u64>,
        limit: Option<u32>,
        oldest_seq: Option<u64>,
    ) -> Result<()> {
        restore_message_rows(
            &self.account,
            &self.inner,
            MessageRead::Timeline {
                conversation_id: conversation_id.to_owned(),
                // Bounds above the largest safely stored JS sequence still delimit
                // the range, including Core's sentinel for confirmed history.
                before_seq: before_seq.map(|seq| seq as f64),
                after_seq: after_seq.map(|seq| seq as f64),
                limit,
                oldest_seq: oldest_seq.map(|seq| seq as f64),
            },
        )
        .await
    }

    async fn persist_message_now(
        &self,
        message: &IMMessage,
        ownership: Arc<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<()> {
        let account = self.account.clone();
        let message = message.clone();
        let conversation = self.retention_preview(&message).await?;
        let cache = self.inner.clone();
        await_storage_write(
            async move {
                persist_message(&account, &message).await?;
                if let Some(conversation) = conversation {
                    persist_conversation(&account, &conversation).await?;
                }
                prune_message_cache(&account, cache.as_ref(), &[message.server_id]).await;
                Ok(())
            },
            Some(ownership),
        )
        .await
    }

    async fn retention_preview(&self, message: &IMMessage) -> Result<Option<Conversation>> {
        if message.retention_state.is_none() {
            return Ok(None);
        }
        let latest_id = latest_message_id(message);
        Ok(self
            .conversations
            .get(&message.conversation_id)
            .await?
            .filter(|conversation| conversation.last_message_id.as_deref() == Some(&latest_id)))
    }

    async fn persist_outgoing_read_updates(
        &self,
        conversation_id: &str,
        sender_user_id: &str,
        read_seq: u64,
        ownership: Arc<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<()> {
        self.restore_window(conversation_id, None, None, None, None)
            .await?;
        for message in self
            .inner
            .outgoing_read_updates(conversation_id, sender_user_id, read_seq)
            .await
        {
            self.persist_message_now(&message, ownership.clone())
                .await?;
            self.inner.save_one(&message).await?;
            prune_message_cache(&self.account, self.inner.as_ref(), &[message.server_id]).await;
        }
        Ok(())
    }
}

impl PersistingConversationStore {
    async fn reserve_write(&self) -> Result<Arc<tokio::sync::OwnedSemaphorePermit>> {
        reserve_write(&self.writes).await
    }

    fn new(
        account: StorageAccount,
        inner: Arc<dyn ConversationCache>,
        messages: Arc<dyn MessageCache>,
        timeline_coverage: Arc<dyn TimelineCoverageStore>,
        writes: Arc<tokio::sync::Semaphore>,
    ) -> Self {
        Self {
            account,
            inner,
            messages,
            timeline_coverage,
            writes,
        }
    }
}

const MESSAGE_ALIAS_MIGRATION: &str = "__storage_message_aliases__";

fn message_alias(conversation: &Conversation) -> Option<(&str, &str)> {
    let to = conversation.conversation_id.trim();
    let from = conversation.channel_id.trim();
    (conversation.conversation_type.is_single_chat_conversation()
        && !from.is_empty()
        && !to.is_empty()
        && from != to)
        .then_some((from, to))
}

/// Re-key historical rows before exposing readers or installing a new identity mapping.
async fn repair_message_alias(
    account: &StorageAccount,
    messages: &Arc<dyn MessageCache>,
    conversation: &Conversation,
    ownership: &Arc<tokio::sync::OwnedSemaphorePermit>,
) -> Result<()> {
    let Some((from, to)) = message_alias(conversation) else {
        return Ok(());
    };
    let query = |limit| MessageRead::Timeline {
        conversation_id: from.to_owned(),
        before_seq: None,
        after_seq: None,
        limit,
        oldest_seq: None,
    };
    restore_message_rows(account, messages, query(Some(1))).await?;
    if messages.get_by_conversation(from, 0, 1).await?.is_empty() {
        return Ok(());
    }
    restore_message_rows(account, messages, query(None)).await?;
    let mut moved = messages.get_by_conversation(from, 0, u32::MAX).await?;
    for message in &mut moved {
        message.conversation_id = to.to_owned();
    }
    let (account, from, to, messages) = (
        account.clone(),
        from.to_owned(),
        to.to_owned(),
        messages.clone(),
    );
    await_storage_write(
        async move {
            let ids: Vec<_> = moved
                .iter()
                .map(|message| message.server_id.clone())
                .collect();
            persist_messages(&account, moved, Vec::new()).await?;
            messages.rewrite_conversation_id(&from, &to).await?;
            prune_message_cache(&account, messages.as_ref(), &ids).await;
            Ok(())
        },
        Some(ownership.clone()),
    )
    .await
}

fn latest_message_id(message: &IMMessage) -> String {
    if !message.server_id.trim().is_empty() {
        return message.server_id.clone();
    }
    message.client_msg_id.clone()
}

fn latest_message_preview(message: &IMMessage) -> Option<String> {
    if message
        .retention_state
        .as_ref()
        .is_some_and(flare_im_core_engine::storage::retention_hides_content)
    {
        return None;
    }
    message.text_for_storage().or_else(|| {
        let preview = message.text_preview.trim();
        (!preview.is_empty()).then(|| preview.to_string())
    })
}

fn hydrate_conversation_latest(
    conversation: &Conversation,
    latest: &IMMessage,
) -> Option<Conversation> {
    let message_id = latest_message_id(latest);
    if message_id.trim().is_empty() {
        return None;
    }

    let preview = latest_message_preview(latest);
    let time = latest.display_time_ms();
    let sender_id = latest.sender_id.clone();
    let max_seq = latest.conversation_seq;
    let latest_preview = MessagePreviewElem {
        message_id: message_id.clone(),
        sender_id: sender_id.clone(),
        r#type: latest.message_type,
        text: preview.clone().unwrap_or_default(),
        time,
    };

    let unchanged = conversation.last_message_id.as_deref() == Some(message_id.as_str())
        && conversation.last_sender_id.as_deref() == Some(sender_id.as_str())
        && conversation.last_message_at == Some(time)
        && conversation.last_message_preview.as_deref() == preview.as_deref()
        && conversation.last_message.as_ref().is_some_and(|current| {
            current.message_id == latest_preview.message_id
                && current.sender_id == latest_preview.sender_id
                && current.r#type == latest_preview.r#type
                && current.text == latest_preview.text
                && current.time == latest_preview.time
        })
        && conversation.max_seq >= max_seq;

    if unchanged {
        return None;
    }

    let mut updated = conversation.clone();
    updated.last_message_id = Some(message_id);
    updated.last_sender_id = Some(sender_id);
    updated.last_message_at = Some(time);
    updated.last_message_preview = preview;
    updated.last_message = Some(latest_preview);
    updated.max_seq = updated.max_seq.max(max_seq);
    updated.updated_at = updated.updated_at.max(time);
    updated.updated_at_ts = Some(updated.updated_at_ts.unwrap_or(0).max(time));
    Some(updated)
}

/// A batch stages one visible preview candidate per conversation. Unread and replay
/// receipts are written independently by ApplyInbound after the host commits these rows.
fn batch_previews(rows: &[IMMessage]) -> Vec<Conversation> {
    let mut latest = HashMap::<&str, &IMMessage>::new();
    for row in rows {
        if row.conversation_id.trim().is_empty()
            || flare_im_core_engine::model::is_user_inbox(&row.conversation_id)
        {
            continue;
        }
        let current = latest.entry(&row.conversation_id).or_insert(row);
        if IMMessage::compare_for_timeline_asc(row, current).is_ge() {
            *current = row;
        }
    }
    latest
        .into_values()
        .filter_map(|message| {
            let shell = Conversation {
                conversation_id: message.conversation_id.clone(),
                conversation_type: message.conversation_type,
                business_type: flare_im_core_engine::storage::projected_business_type(message)
                    .into(),
                channel_id: message.channel_id.clone(),
                created_at: message.display_time_ms(),
                ..Default::default()
            };
            hydrate_conversation_latest(&shell, message)
        })
        .collect()
}

async fn hydrate_conversation_latest_from_messages(
    account: &StorageAccount,
    messages: &Arc<dyn MessageCache>,
    conversations: &Arc<dyn ConversationCache>,
    conversation: &Conversation,
    ownership: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
) -> Result<Option<Conversation>> {
    let conversation_id = conversation.conversation_id.trim();
    if conversation_id.is_empty() {
        return Ok(None);
    }
    let latest = messages.get_by_conversation(conversation_id, 0, 1).await?;
    let Some(latest) = latest.first() else {
        return Ok(None);
    };
    let Some(hydrated) = hydrate_conversation_latest(conversation, latest) else {
        return Ok(None);
    };
    ConversationWriter::save_one(conversations.as_ref(), &hydrated).await?;
    let Some(hydrated) = conversations.get(conversation_id).await? else {
        return Ok(None);
    };
    persist_conversation_now(account, hydrated.clone(), ownership).await?;
    Ok(Some(hydrated))
}

async fn hydrate_all_conversation_latest_from_messages(
    account: &StorageAccount,
    messages: &Arc<dyn MessageCache>,
    conversations: &Arc<dyn ConversationCache>,
    ownership: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
) -> Result<()> {
    let list = conversations.list().await?;
    for conversation in list {
        let _ = hydrate_conversation_latest_from_messages(
            account,
            messages,
            conversations,
            &conversation,
            ownership.clone(),
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
impl PersistingSyncCursorStore {
    fn new(account: StorageAccount, inner: Arc<dyn SyncCursorStore>) -> Self {
        Self {
            account,
            inner,
            writes: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }
}

struct IndexedDbOutgoingPersistence(StorageAccount);

#[async_trait(?Send)]
impl OutgoingPersistence for IndexedDbOutgoingPersistence {
    async fn commit(
        &self,
        message: IMMessage,
        summary: Conversation,
        pending: Option<PendingSendVo>,
    ) -> Result<()> {
        super::host::commit_outgoing(&self.0, message, summary, pending).await
    }
}

struct PersistingOutgoingStore {
    account: StorageAccount,
    messages: Arc<dyn MessageCache>,
    memory: Arc<dyn OutgoingCache>,
    writes: Arc<tokio::sync::Semaphore>,
}

impl PersistingOutgoingStore {
    async fn commit(&self, message: IMMessage, entry: Option<PendingSendVo>) -> Result<bool> {
        let permit = reserve_write(&self.writes).await?;
        let user = self.account.clone();
        let memory = self.memory.clone();
        let messages = self.messages.clone();
        await_storage_write(
            async move {
                restore_message_rows(
                    &user,
                    &messages,
                    MessageRead::Ids {
                        ids: vec![message.server_id.clone(), message.client_msg_id.clone()],
                    },
                )
                .await?;
                let persistence = IndexedDbOutgoingPersistence(user.clone());
                let committed = memory
                    .commit_through(&message, entry.as_ref(), &persistence)
                    .await?;
                let ids = [message.server_id];
                prune_message_cache(&user, messages.as_ref(), if committed { &ids } else { &[] })
                    .await;
                Ok(committed)
            },
            Some(permit),
        )
        .await
    }
}

#[async_trait]
impl flare_im_core_engine::storage::OutgoingSendStore for PersistingOutgoingStore {
    fn survives_restart(&self) -> bool {
        true
    }

    async fn enqueue_send(&self, message: &IMMessage, entry: &PendingSendVo) -> Result<()> {
        self.commit(message.clone(), Some(entry.clone()))
            .await
            .map(|_| ())
    }
    async fn complete_send(&self, message: &IMMessage) -> Result<bool> {
        self.commit(message.clone(), None).await
    }
}

#[async_trait]
impl SyncCursorReader for PersistingSyncCursorStore {
    async fn get_raw(&self, key: &str) -> Result<Option<String>> {
        self.inner.get_raw(key).await
    }

    async fn get_conversation_cursor(
        &self,
        user_id: &str,
        conversation_id: &str,
    ) -> Result<Option<flare_im_core_engine::storage::SyncCursorVo>> {
        self.inner
            .get_conversation_cursor(user_id, conversation_id)
            .await
    }
}

#[async_trait]
impl SyncCursorWriter for PersistingSyncCursorStore {
    async fn save_raw(&self, key: &str, cursor: &str) -> Result<()> {
        let ownership = reserve_write(&self.writes).await?;
        let (account, key, cursor, inner) = (
            self.account.clone(),
            key.to_owned(),
            cursor.to_owned(),
            self.inner.clone(),
        );
        await_storage_write(
            async move {
                persist_cursor(&account, &key, &cursor).await?;
                inner.save_raw(&key, &cursor).await
            },
            Some(ownership),
        )
        .await
    }

    async fn save_conversation_cursor(
        &self,
        cursor: &flare_im_core_engine::storage::SyncCursorVo,
    ) -> Result<()> {
        let ownership = reserve_write(&self.writes).await?;
        let (account, mut cursor, inner) =
            (self.account.clone(), cursor.clone(), self.inner.clone());
        await_storage_write(
            async move {
                if let Some(previous) = inner
                    .get_conversation_cursor(&cursor.user_id, &cursor.conversation_id)
                    .await?
                {
                    cursor.last_seq = cursor.last_seq.max(previous.last_seq);
                    cursor.synced_at = cursor.synced_at.max(previous.synced_at);
                }
                let key = format!("{}:{}", cursor.user_id, cursor.conversation_id);
                let value = format!("{}:{}", cursor.last_seq, cursor.synced_at);
                persist_cursor(&account, &key, &value).await?;
                inner.save_conversation_cursor(&cursor).await
            },
            Some(ownership),
        )
        .await
    }
}

#[async_trait]
impl PendingSendReader for PersistingPendingSendStore {
    async fn get(&self, client_msg_id: &str) -> Result<Option<PendingSendVo>> {
        self.inner_reader.get(client_msg_id).await
    }

    async fn list(&self) -> Result<Vec<PendingSendVo>> {
        self.inner_reader.list().await
    }

    async fn take_oldest(&self) -> Result<Option<PendingSendVo>> {
        self.inner_reader.take_oldest().await
    }

    async fn list_oldest_excluding(
        &self,
        excluded_client_msg_ids: &[String],
        limit: usize,
    ) -> Result<Vec<PendingSendVo>> {
        self.inner_reader
            .list_oldest_excluding(excluded_client_msg_ids, limit)
            .await
    }
}

#[async_trait]
impl PendingSendWriter for PersistingPendingSendStore {
    async fn push(&self, entry: PendingSendVo) -> Result<()> {
        let ownership = reserve_write(&self.writes).await?;
        let (account, inner) = (self.account.clone(), self.inner_writer.clone());
        await_storage_write(
            async move {
                persist_pending_send(&account, &entry).await?;
                inner.push(entry).await
            },
            Some(ownership),
        )
        .await
    }

    async fn pop(&self, client_msg_id: &str) -> Result<Option<PendingSendVo>> {
        let ownership = reserve_write(&self.writes).await?;
        let (account, id, inner) = (
            self.account.clone(),
            client_msg_id.to_owned(),
            self.inner_writer.clone(),
        );
        await_storage_write(
            async move {
                delete_pending_send(&account, &id).await?;
                inner.pop(&id).await
            },
            Some(ownership),
        )
        .await
    }
}

#[cfg(test)]
async fn build_web_store_provider(
    host: Arc<StorageHost>,
    namespace: &str,
    app_id: &str,
    user_id: &str,
) -> Result<StoreProvider> {
    let scope = flare_im_core_engine::storage::local_storage_scope(namespace, app_id, user_id);
    let writes = account_writes(&scope);
    build_account_store(
        StorageAccount::new(host, scope),
        user_id.trim().into(),
        writes,
    )
    .await
}

pub(crate) async fn build_account_store(
    account: StorageAccount,
    account_user_id: String,
    writes: Arc<tokio::sync::Semaphore>,
) -> Result<StoreProvider> {
    account.ensure_open()?;
    if !account.host.configured() {
        let mut store = in_memory_im_provider();
        store.plugin_commands = Some(Arc::new(
            super::plugin_command::IndexedDbPluginCommandStore {
                user_id: account_user_id.clone(),
            },
        ));
        store.plugin_consents = Some(Arc::new(
            super::plugin_consent::IndexedDbPluginConsentStore {
                user_id: account_user_id.clone(),
            },
        ));
        store.plugin_bundle_storage = Some(Arc::new(
            super::plugin_bundle_storage::IndexedDbPluginBundleStorage {
                user_id: account_user_id.clone(),
            },
        ));
        store.copy_image_account = Some(Arc::new(account));
        return Ok(store);
    }

    let cache = in_memory_cache();
    let opening = reserve_write(&writes).await?;
    restore_account_cache(&account, &cache, &opening).await?;
    let conversations = cache.conversations;
    let messages = cache.messages;
    let cursors = cache.cursors;
    drop(opening);
    account.ensure_open()?;
    let outgoing = Arc::new(PersistingOutgoingStore {
        account: account.clone(),
        messages: messages.clone(),
        writes: writes.clone(),
        memory: cache.outgoing,
    });
    let pending = Arc::new(PersistingPendingSendStore {
        account: account.clone(),
        inner_reader: cache.pending_reader,
        inner_writer: cache.pending_writer,
        writes: writes.clone(),
    });
    let cursors = Arc::new(PersistingSyncCursorStore {
        account: account.clone(),
        inner: cursors,
        writes: writes.clone(),
    });
    // Persist coverage in the cursor store alongside other account cursors.
    let timeline_coverage = timeline_coverage_for(cursors.clone());

    Ok(StoreProvider {
        plugin_commands: Some(Arc::new(
            super::plugin_command::IndexedDbPluginCommandStore {
                user_id: account_user_id.clone(),
            },
        )),
        plugin_consents: Some(Arc::new(
            super::plugin_consent::IndexedDbPluginConsentStore {
                user_id: account_user_id.clone(),
            },
        )),
        // Per (app, user, plugin) in IndexedDB, removed on sign-out.
        plugin_bundle_storage: Some(Arc::new(
            super::plugin_bundle_storage::IndexedDbPluginBundleStorage {
                user_id: account_user_id.clone(),
            },
        )),
        messages: Arc::new(PersistingMessageStore::new(
            account.clone(),
            messages.clone(),
            conversations.clone(),
            writes.clone(),
        )),
        conversations: Arc::new(PersistingConversationStore::new(
            account.clone(),
            conversations,
            messages,
            timeline_coverage.clone(),
            writes,
        )),
        conversation_participants: None,
        cursors,
        timeline_coverage,
        outgoing: Some(outgoing),
        pending_send_reader: Some(pending.clone()),
        pending_send_writer: Some(pending),
        upload_manifest_store: None,
        // The host owns browser media bytes. Keep native cache-based prefetch disabled.
        media_cache_store: None,
        media_cache_invalidation: Some(Arc::new(account.clone())),
        sent_picture_cache: Some(Arc::new(account.clone())),
        copy_image_account: Some(Arc::new(account)),
        media_cache_admin: None,
        user_file_download_store: None,
        user_profiles_reader: Some(cache.profiles_reader),
        user_profiles_writer: Some(cache.profiles_writer),
        extension_records: Some(Arc::new(
            crate::extension_records::IndexedDbExtensionRecords,
        )),
    })
}

async fn restore_account_cache(
    account: &StorageAccount,
    cache: &StorageCache,
    opening: &Arc<tokio::sync::OwnedSemaphorePermit>,
) -> Result<()> {
    let messages = &cache.messages;
    let conversations = &cache.conversations;
    let cursors = &cache.cursors;
    {
        let snapshot = load_snapshot(account).await?;
        if !snapshot.messages.is_empty() {
            let restored: Vec<IMMessage> = snapshot
                .messages
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_>>()?;
            MessageWriter::save_batch(messages.as_ref(), &restored).await?;
            if loads_messages_on_demand(account) {
                let ids: Vec<_> = restored
                    .into_iter()
                    .map(|message| message.server_id)
                    .collect();
                prune_message_cache(account, messages.as_ref(), &ids).await;
            }
        }
        if !snapshot.conversations.is_empty() {
            // Stores written before names were projected may hold an id as the name; the
            // memory store clears it on save, and the cleared rows are written back once.
            let id_named: Vec<String> = snapshot
                .conversations
                .iter()
                .filter(|conversation| stored_name_is_an_id(conversation))
                .map(|conversation| conversation.conversation_id.clone())
                .collect();
            conversations
                .restore_local_snapshot(&snapshot.conversations)
                .await?;
            if !snapshot.preview_repairs.is_empty() {
                let repaired = snapshot
                    .preview_repairs
                    .into_iter()
                    .map(TryInto::try_into)
                    .collect::<Result<Vec<IMMessage>>>()?;
                if let Some(staged) =
                    persist_messages(account, vec![], batch_previews(&repaired)).await?
                {
                    conversations.install_staged_previews(staged).await;
                }
            }
            for conversation_id in id_named {
                if let Some(conversation) = conversations.get(&conversation_id).await? {
                    persist_conversation_now(account, conversation, Some(opening.clone())).await?;
                }
            }
        }
        for (key, value) in snapshot.cursors {
            SyncCursorWriter::save_raw(cursors.as_ref(), &key, &value).await?;
        }
        for entry in snapshot.pending_sends {
            cache.pending_writer.push(entry.try_into()?).await?;
        }
    }
    if SyncCursorReader::get_raw(cursors.as_ref(), MESSAGE_ALIAS_MIGRATION)
        .await?
        .is_none()
    {
        let summaries = conversations.list().await?;
        let mut aliases = summaries
            .iter()
            .filter(|conversation| message_alias(conversation).is_some())
            .peekable();
        if aliases.peek().is_some() {
            for conversation in aliases {
                repair_message_alias(account, messages, conversation, opening).await?;
            }
            let account = account.clone();
            await_storage_write(
                async move { persist_cursor(&account, MESSAGE_ALIAS_MIGRATION, "1").await },
                Some(opening.clone()),
            )
            .await?;
        }
    }
    if !loads_messages_on_demand(account) {
        hydrate_all_conversation_latest_from_messages(
            account,
            messages,
            conversations,
            Some(opening.clone()),
        )
        .await?;
    }

    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/storage/indexeddb/provider/tests.rs"]
mod durability_tests;
