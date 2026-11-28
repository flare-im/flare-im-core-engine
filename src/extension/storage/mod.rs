//! Storage contract used by hosts and extensions.

pub mod cache;
pub mod snapshot;
use async_trait::async_trait;
use std::collections::HashMap;
use tokio::sync::RwLock;

use crate::domain::transaction::{StorePorts, pending_sends, require_reliable_outbox};
use crate::error::Result;

use crate::domain::{
    ConversationParticipantStore, ConversationStore, MediaCacheAdmin, MediaCacheStore,
    MessageStore, ParticipantDisplaySnapshot, PendingSendReader, PendingSendWriter,
    SyncCursorStore, TimelineCoverageStore, UploadManifestStore, UserFileDownloadStore,
    UserProfile, UserReader, UserWriter,
};
use std::sync::Arc;

/// A composition root opens its backend for the account selected by prepare.
#[async_trait::async_trait]
pub trait AccountStoreOpener: std::any::Any + Send + Sync {
    async fn open(
        &self,
        data_root: &std::path::Path,
        tenant: &str,
        user: &str,
    ) -> Result<StoreProvider>;

    /// Optional host credential vault and its namespace/tenant, shared across reconnects.
    fn credential_store(
        &self,
        _tenant: &str,
    ) -> Option<(
        Arc<dyn crate::domain::transaction::SecureKeyStore>,
        String,
        String,
    )> {
        None
    }
}

pub enum LoginDbKind {
    Open(Arc<dyn AccountStoreOpener>),
    Provided(Box<StoreProvider>),
}

impl LoginDbKind {
    /// Use an already opened provider for this login.
    pub fn provided(stores: StoreProvider) -> Self {
        Self::Provided(Box::new(stores))
    }
}

/// 存储提供者 — 统一持有各 Store；待发/用户资料使用 domain Reader/Writer 分开持有
pub struct StoreProvider {
    pub plugin_commands: Option<Arc<dyn crate::extension::capability::port::PluginCommandStore>>,
    /// 插件能力同意记录（用户库）；没有时进程内保存，重启后重新询问。
    pub plugin_consents: Option<Arc<dyn crate::extension::capability::port::PluginConsentStore>>,
    /// 插件 Web 包经桥存的数据（用户库独立表）；没有时进程内保存。
    pub plugin_bundle_storage:
        Option<Arc<dyn crate::extension::capability::port::PluginBundleStorage>>,
    pub messages: Arc<dyn MessageStore>,
    pub conversations: Arc<dyn ConversationStore>,
    pub conversation_participants: Option<Arc<dyn ConversationParticipantStore>>,
    pub cursors: Arc<dyn SyncCursorStore>,
    /// 时间线已证实连续区间：有没有更早的消息、往旧翻页何时回填，只由它回答。
    pub timeline_coverage: Arc<dyn TimelineCoverageStore>,
    /// Account-scoped atomic commits for a provider with a reliable outbox.
    pub outgoing: Option<Arc<dyn crate::domain::OutgoingSendStore>>,
    pub pending_send_reader: Option<Arc<dyn PendingSendReader>>,
    pub pending_send_writer: Option<Arc<dyn PendingSendWriter>>,
    pub upload_manifest_store: Option<Arc<dyn UploadManifestStore>>,
    pub media_cache_store: Option<Arc<dyn MediaCacheStore>>,
    pub media_cache_admin: Option<Arc<dyn MediaCacheAdmin>>,
    pub user_file_download_store: Option<Arc<dyn UserFileDownloadStore>>,
    pub user_profiles_reader: Option<Arc<dyn UserReader>>,
    pub user_profiles_writer: Option<Arc<dyn UserWriter>>,
    /// Record backend for partitions extensions declare, in the account's own storage.
    pub extension_records: Option<Arc<dyn crate::extension::records::RecordBackend>>,
}

impl StoreProvider {
    pub(crate) fn store_ports(&self) -> StorePorts {
        StorePorts {
            messages: self.messages.clone(),
            conversations: self.conversations.clone(),
            conversation_participants: self.conversation_participants.clone(),
            cursors: self.cursors.clone(),
            timeline_coverage: self.timeline_coverage.clone(),
            user_profiles_reader: self.user_profiles_reader.clone(),
            user_profiles_writer: self.user_profiles_writer.clone(),
        }
    }

    pub fn require_reliable_outbox(&self) -> Result<()> {
        require_reliable_outbox(
            self.outgoing.is_some(),
            self.pending_send_reader.is_some(),
            self.pending_send_writer.is_some(),
        )
    }

    /// The paired reader and writer for the durable send queue.
    pub fn pending_sends(
        &self,
    ) -> Option<(Arc<dyn PendingSendReader>, Arc<dyn PendingSendWriter>)> {
        pending_sends(&self.pending_send_reader, &self.pending_send_writer)
    }

    /// The configured profile reader, or an empty volatile store.
    pub fn user_profiles_or_memory(&self) -> Arc<dyn UserReader> {
        profile_reader(self.user_profiles_reader.as_ref())
    }

    pub fn user_profiles_writer_or_memory(&self) -> Arc<dyn UserWriter> {
        profile_writer(self.user_profiles_writer.as_ref())
    }

    pub async fn save_user_profiles(&self, profiles: &[UserProfile]) -> Result<()> {
        self.user_profiles_writer_or_memory()
            .save_batch(profiles)
            .await
    }

    pub async fn apply_participant_display(
        &self,
        snapshots: &[ParticipantDisplaySnapshot],
    ) -> Result<Vec<String>> {
        apply_participant_display(self.conversations.as_ref(), snapshots).await
    }

    pub async fn apply_user_profile(&self, profile: &UserProfile) -> Result<Vec<String>> {
        self.save_user_profiles(std::slice::from_ref(profile))
            .await?;
        self.apply_user_profile_local_views(profile).await
    }

    pub async fn apply_user_profile_local_views(
        &self,
        profile: &UserProfile,
    ) -> Result<Vec<String>> {
        apply_profile_views(
            self.conversations.as_ref(),
            self.conversation_participants.as_deref(),
            profile,
        )
        .await
    }
}

pub(crate) fn profile_reader(reader: Option<&Arc<dyn UserReader>>) -> Arc<dyn UserReader> {
    reader
        .cloned()
        .unwrap_or_else(|| Arc::new(MemoryUserProfileStore::new()))
}

pub(crate) fn profile_writer(writer: Option<&Arc<dyn UserWriter>>) -> Arc<dyn UserWriter> {
    writer
        .cloned()
        .unwrap_or_else(|| Arc::new(MemoryUserProfileStore::new()))
}

pub(crate) async fn save_core_profiles(
    stores: &StorePorts,
    profiles: &[UserProfile],
) -> Result<()> {
    profile_writer(stores.user_profiles_writer.as_ref())
        .save_batch(profiles)
        .await
}

pub(crate) async fn apply_core_profile(
    stores: &StorePorts,
    profile: &UserProfile,
) -> Result<Vec<String>> {
    save_core_profiles(stores, std::slice::from_ref(profile)).await?;
    apply_profile_views(
        stores.conversations.as_ref(),
        stores.conversation_participants.as_deref(),
        profile,
    )
    .await
}

pub(crate) async fn apply_participant_display(
    conversations: &dyn ConversationStore,
    snapshots: &[ParticipantDisplaySnapshot],
) -> Result<Vec<String>> {
    if snapshots.is_empty() {
        return Ok(Vec::new());
    }
    conversations.save_member_nicknames(snapshots).await
}

pub(crate) async fn apply_profile_views(
    conversations: &dyn ConversationStore,
    participants: Option<&dyn ConversationParticipantStore>,
    profile: &UserProfile,
) -> Result<Vec<String>> {
    if let Some(participants) = participants {
        participants
            .patch_user_avatar(&profile.user_id, &profile.avatar_url)
            .await?;
    }
    conversations
        .apply_user_profile_snapshot(&profile.user_id, &profile.nickname, &profile.avatar_url)
        .await
}
impl Clone for StoreProvider {
    fn clone(&self) -> Self {
        Self {
            plugin_commands: self.plugin_commands.clone(),
            plugin_consents: self.plugin_consents.clone(),
            plugin_bundle_storage: self.plugin_bundle_storage.clone(),
            messages: self.messages.clone(),
            conversations: self.conversations.clone(),
            conversation_participants: self.conversation_participants.clone(),
            cursors: self.cursors.clone(),
            timeline_coverage: self.timeline_coverage.clone(),
            outgoing: self.outgoing.clone(),
            pending_send_reader: self.pending_send_reader.clone(),
            pending_send_writer: self.pending_send_writer.clone(),
            upload_manifest_store: self.upload_manifest_store.clone(),
            media_cache_store: self.media_cache_store.clone(),
            media_cache_admin: self.media_cache_admin.clone(),
            user_file_download_store: self.user_file_download_store.clone(),
            user_profiles_reader: self.user_profiles_reader.clone(),
            user_profiles_writer: self.user_profiles_writer.clone(),
            extension_records: self.extension_records.clone(),
        }
    }
}

/// 内存用户资料存储（未配置 SQLite 时由 StoreProvider 提供）
pub struct MemoryUserProfileStore {
    data: Arc<RwLock<HashMap<String, UserProfile>>>,
}

impl MemoryUserProfileStore {
    pub fn new() -> Self {
        Self {
            data: Arc::new(RwLock::new(HashMap::new())),
        }
    }
}

impl Default for MemoryUserProfileStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl UserReader for MemoryUserProfileStore {
    async fn get(&self, user_id: &str) -> Result<Option<UserProfile>> {
        let data = self.data.read().await;
        Ok(data.get(user_id).cloned())
    }
}

#[async_trait]
impl UserWriter for MemoryUserProfileStore {
    async fn save_batch(&self, profiles: &[UserProfile]) -> Result<()> {
        let mut data = self.data.write().await;
        for p in profiles {
            data.insert(p.user_id.clone(), p.clone());
        }
        Ok(())
    }
}
