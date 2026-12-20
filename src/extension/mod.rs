//! SDK extension installation.
//!
//! Business SDKs should integrate through this
//! boundary: register sync tasks, interceptors, capability plugins, profile
//! providers, or notification handlers without changing the IM core API.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use crate::domain::conversation::{
    model::{LocalConversationClearResult, LocalConversationVisibility},
    port::ClearLocalHistory,
};
use crate::domain::notification::port::{NotificationHandler, NotificationPreviewProvider};
use crate::domain::people::event::NameChange;
use crate::domain::transaction::StorePorts;
use crate::domain::{Conversation, IMMessage};
use crate::domain::{ConversationIdentityService, UserProfile};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{ConversationEvent, EventBus, SdkEvent};
use crate::extension::sync::SyncTask;
pub mod storage;
pub(crate) mod sync;

pub mod capability;
pub mod committed;
pub mod encryption;
pub mod metrics;
pub mod realtime;
pub mod records;
mod slots;
pub use slots::ExtensionSlots;

/// E2EE 的参考 codec（XChaCha20-Poly1305 + X25519）。
/// 需要 `e2ee` feature —— 不用 E2EE 的接入方不该背上密码学依赖。
#[cfg(feature = "e2ee")]
pub mod e2ee_codec;
pub mod middleware;

use capability::SdkCapabilityPlugin;
use middleware::{EventInterceptor, MessageInterceptor};

#[derive(Default)]
pub struct ExtensionRegistry {
    pub sync_tasks: Vec<Arc<dyn SyncTask>>,
    pub message_interceptors: Vec<Arc<dyn MessageInterceptor>>,
    pub event_interceptors: Vec<Arc<dyn EventInterceptor>>,
    pub capability_plugins: Vec<Arc<dyn SdkCapabilityPlugin>>,
    pub notification_handlers: Vec<Arc<dyn NotificationHandler>>,
    pub lifecycles: Vec<Arc<dyn ExtensionLifecycle>>,
    pub profile_providers: Vec<Arc<dyn ProfileProvider>>,
    pub conversation_projection_sources: Vec<Arc<dyn ConversationProjectionSource>>,
    pub content_codecs: Vec<Arc<dyn ContentCodec>>,
    pub migrations: Vec<Arc<dyn ExtensionMigration>>,
    pub partitions: Vec<records::PartitionDecl>,
    pub notification_previews: Vec<Arc<dyn NotificationPreviewProvider>>,
    /// Capability packet subscriptions, by namespace.
    pub realtime_handlers: Vec<(String, Arc<dyn realtime::RealtimePacketHandler>)>,
}

impl ExtensionRegistry {
    pub fn add_sync_task(&mut self, task: Arc<dyn SyncTask>) {
        self.sync_tasks.push(task);
    }

    pub fn add_message_interceptor(&mut self, interceptor: Arc<dyn MessageInterceptor>) {
        self.message_interceptors.push(interceptor);
    }

    pub fn add_event_interceptor(&mut self, interceptor: Arc<dyn EventInterceptor>) {
        self.event_interceptors.push(interceptor);
    }

    pub fn add_capability_plugin(&mut self, plugin: Arc<dyn SdkCapabilityPlugin>) {
        self.capability_plugins.push(plugin);
    }

    pub fn add_notification_handler(&mut self, handler: Arc<dyn NotificationHandler>) {
        self.notification_handlers.push(handler);
    }

    pub fn add_lifecycle(&mut self, lifecycle: Arc<dyn ExtensionLifecycle>) {
        self.lifecycles.push(lifecycle);
    }

    pub fn add_profile_provider(&mut self, provider: Arc<dyn ProfileProvider>) {
        self.profile_providers.push(provider);
    }

    pub fn add_conversation_projection_source(
        &mut self,
        source: Arc<dyn ConversationProjectionSource>,
    ) {
        self.conversation_projection_sources.push(source);
    }

    pub fn add_content_codec(&mut self, codec: Arc<dyn ContentCodec>) {
        self.content_codecs.push(codec);
    }

    pub fn add_migration(&mut self, migration: Arc<dyn ExtensionMigration>) {
        self.migrations.push(migration);
    }

    /// Declares a record partition under this extension's own namespace. Its contexts
    /// open it with [`ExtensionContext::partition`]; Core supplies the backend.
    pub fn add_partition(&mut self, partition: records::PartitionDecl) {
        self.partitions.push(partition);
    }

    /// Registers the alert text of this extension's notification types (`provider.namespace()`
    /// and below, inside the extension's namespace).
    pub fn add_notification_preview(&mut self, provider: Arc<dyn NotificationPreviewProvider>) {
        self.notification_previews.push(provider);
    }

    /// Subscribes `handler` to the downlink capability packets whose `capability_id` is
    /// `namespace` or under it (`namespace` inside the extension's namespace). They are
    /// online-only wake-ups; Core never stores them.
    pub fn add_realtime_handler(
        &mut self,
        namespace: impl Into<String>,
        handler: Arc<dyn realtime::RealtimePacketHandler>,
    ) {
        self.realtime_handlers.push((namespace.into(), handler));
    }
}

/// Installation identity within one host. The descriptor version describes
/// the SDK contract, while a migration's version belongs to its own data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionDescriptor {
    pub namespace: String,
    pub contract_version: u32,
    /// Partitions the extension declared at install time, all under `namespace`.
    pub partitions: Vec<records::PartitionDecl>,
}

impl ExtensionDescriptor {
    pub fn from_extension(extension: &impl SdkExtension) -> Result<Self> {
        let ns = extension.namespace();
        if ns.is_empty()
            || ns == records::PLUGIN_CATALOG_NAMESPACE
            || ns.len() > 128
            || !ns.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "invalid extension namespace",
            ));
        }
        if extension.contract_version() != 1 {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "unsupported extension descriptor version",
            ));
        }
        Ok(Self {
            namespace: ns.into(),
            contract_version: 1,
            partitions: Vec::new(),
        })
    }
}

pub trait SdkExtension: Send + Sync {
    fn namespace(&self) -> &str;
    fn contract_version(&self) -> u32 {
        1
    }
    fn install(&self, registry: &mut ExtensionRegistry) -> Result<()>;
}

pub fn generate_single_chat_conversation_id(current_user_id: &str, peer_user_id: &str) -> String {
    crate::domain::conversation::model::id::generate_single_chat_conversation_id(
        current_user_id,
        peer_user_id,
    )
}

pub fn generate_group_conversation_id(group_id: &str) -> String {
    crate::domain::conversation::model::id::generate_group_conversation_id(group_id)
}

pub fn repair_single_chat_channel(
    conversation: &mut Conversation,
    current_user_id: &str,
    peer_hint: Option<&str>,
) -> bool {
    ConversationIdentityService::repair_single_chat_channel(
        conversation,
        current_user_id,
        peer_hint,
    )
}

pub fn merge_or_create_conversation(
    existing: Option<Conversation>,
    conversation_id: String,
    current_user_id: &str,
    source_id: &str,
    conversation_type: &crate::domain::conversation::model::ConversationType,
) -> (Conversation, bool) {
    let service = ConversationIdentityService;
    service.merge_or_create(
        existing,
        conversation_id,
        current_user_id,
        source_id,
        conversation_type,
    )
}

struct ProjectionSlot {
    revoked: std::sync::Mutex<tokio::sync::watch::Sender<bool>>,
    transitions: tokio::sync::Mutex<()>,
    writes: Arc<tokio::sync::RwLock<()>>,
}

impl Default for ProjectionSlot {
    fn default() -> Self {
        Self {
            revoked: std::sync::Mutex::new(tokio::sync::watch::channel(false).0),
            transitions: Default::default(),
            writes: Default::default(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct ProjectionGrant {
    pub(crate) revoked: tokio::sync::watch::Receiver<bool>,
    writes: Arc<tokio::sync::RwLock<()>>,
}

#[derive(Clone, Default)]
pub struct ExtensionRuntime {
    descriptors: Vec<ExtensionDescriptor>,
    projection_grants: Arc<HashMap<String, ProjectionSlot>>,
    lifecycles: Vec<Arc<dyn ExtensionLifecycle>>,
    profile_providers: Vec<Arc<dyn ProfileProvider>>,
    conversation_projection_sources: Vec<Arc<dyn ConversationProjectionSource>>,
    content_codecs: Vec<Arc<dyn ContentCodec>>,
    migrations: Vec<Arc<dyn ExtensionMigration>>,
}

impl ExtensionRuntime {
    pub fn new(
        lifecycles: Vec<Arc<dyn ExtensionLifecycle>>,
        profile_providers: Vec<Arc<dyn ProfileProvider>>,
        conversation_projection_sources: Vec<Arc<dyn ConversationProjectionSource>>,
        content_codecs: Vec<Arc<dyn ContentCodec>>,
        migrations: Vec<Arc<dyn ExtensionMigration>>,
    ) -> Self {
        Self {
            descriptors: Vec::new(),
            projection_grants: Default::default(),
            lifecycles,
            profile_providers,
            conversation_projection_sources,
            content_codecs,
            migrations,
        }
    }

    pub(crate) fn with_descriptors(mut self, descriptors: Vec<ExtensionDescriptor>) -> Self {
        self.projection_grants = Arc::new(
            descriptors
                .iter()
                .map(|d| (d.namespace.clone(), ProjectionSlot::default()))
                .collect(),
        );
        self.descriptors = descriptors;
        self
    }

    pub(crate) fn projection_grant(&self, namespace: &str) -> Result<ProjectionGrant> {
        let slot = self.projection_grants.get(namespace).ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::InvalidParameter, "unknown extension")
        })?;
        let grant = slot.revoked.lock().unwrap_or_else(|p| p.into_inner());
        if *grant.borrow() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "extension projection is disabled",
            ));
        }
        Ok(ProjectionGrant {
            revoked: grant.subscribe(),
            writes: slot.writes.clone(),
        })
    }

    /// Revokes existing projection handles and waits for admitted commits. A fresh
    /// grant is issued only after the previous transition finishes.
    pub async fn set_projection_enabled(&self, namespace: &str, enabled: bool) -> Result<()> {
        let slot = self.projection_grants.get(namespace).ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::InvalidParameter, "unknown extension")
        })?;
        let _transition = slot.transitions.lock().await;
        if enabled {
            // Also drains if a previous caller cancelled its disable while waiting.
            let _drained = slot.writes.write().await;
            let mut grant = slot.revoked.lock().unwrap_or_else(|p| p.into_inner());
            if *grant.borrow() {
                *grant = tokio::sync::watch::channel(false).0;
            }
        } else {
            slot.revoked
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .send_replace(true);
            let _drained = slot.writes.write().await;
        }
        Ok(())
    }

    pub fn descriptors(&self) -> &[ExtensionDescriptor] {
        &self.descriptors
    }

    pub fn is_empty(&self) -> bool {
        self.descriptors.is_empty()
            && self.lifecycles.is_empty()
            && self.profile_providers.is_empty()
            && self.conversation_projection_sources.is_empty()
            && self.content_codecs.is_empty()
            && self.migrations.is_empty()
    }

    pub fn lifecycle_count(&self) -> usize {
        self.lifecycles.len()
    }

    pub fn profile_provider_count(&self) -> usize {
        self.profile_providers.len()
    }

    pub fn conversation_projection_source_count(&self) -> usize {
        self.conversation_projection_sources.len()
    }

    pub fn content_codec_count(&self) -> usize {
        self.content_codecs.len()
    }

    pub fn migration_count(&self) -> usize {
        self.migrations.len()
    }

    pub fn lifecycles(&self) -> &[Arc<dyn ExtensionLifecycle>] {
        &self.lifecycles
    }

    pub fn profile_providers(&self) -> &[Arc<dyn ProfileProvider>] {
        &self.profile_providers
    }

    pub fn conversation_projection_sources(&self) -> &[Arc<dyn ConversationProjectionSource>] {
        &self.conversation_projection_sources
    }

    pub fn content_codecs(&self) -> &[Arc<dyn ContentCodec>] {
        &self.content_codecs
    }

    pub fn migrations(&self) -> &[Arc<dyn ExtensionMigration>] {
        &self.migrations
    }

    async fn notify(&self, scope: &LifecycleScope, event: LifecycleEvent) -> Result<()> {
        let results = futures::future::join_all(self.lifecycles.iter().map(|hook| async move {
            // Disabled: the extension may not act for this account until re-enabled.
            let Ok(context) = self.granted_context(hook.namespace(), scope) else {
                return Ok(());
            };
            let context = ExtensionLifecycleContext::new(context, scope.current_user_id.clone());
            let context = &context;
            let work = match event {
                LifecycleEvent::Login => hook.on_login(context),
                LifecycleEvent::Connect => hook.on_connect(context),
                LifecycleEvent::Disconnect => hook.on_disconnect(context),
                LifecycleEvent::Logout => hook.on_logout(context),
            };
            use futures::FutureExt;
            let work = std::panic::AssertUnwindSafe(work).catch_unwind();
            let result = crate::domain::link::port::timeout(
                scope.clock,
                std::time::Duration::from_secs(3),
                work,
            )
            .await
            .map_err(|_| {
                CoreSdkError::localized(
                    ErrorCode::OperationTimeout,
                    format!("extension lifecycle timed out: {}", hook.namespace()),
                )
            })?;
            result.map_err(|_| {
                CoreSdkError::localized(
                    ErrorCode::InternalError,
                    format!("extension lifecycle panicked: {}", hook.namespace()),
                )
            })?
        }))
        .await;
        results.into_iter().collect()
    }

    /// A context granted to `namespace`; Err while the extension is disabled.
    pub(crate) fn granted_context(
        &self,
        namespace: &str,
        scope: &LifecycleScope,
    ) -> Result<ExtensionContext> {
        let grant = self.projection_grant(namespace)?;
        let records = match (&scope.records, &scope.current_user_id) {
            (Some(account), Some(user)) => Some(PartitionSource {
                tasks: scope.tasks,
                backend: account.backend.clone(),
                scope: records::RecordScope {
                    app: account.app.clone(),
                    user: user.clone(),
                    namespace: namespace.to_owned(),
                    partition: String::new(),
                },
                declared: self
                    .descriptors
                    .iter()
                    .find(|d| d.namespace == namespace)
                    .map(|d| d.partitions.clone())
                    .unwrap_or_default(),
                session: account.session.clone(),
                grant: grant.clone(),
            }),
            _ => None,
        };
        let mut context = ExtensionContext::from_core_granted(
            scope.stores.clone(),
            scope.bus.clone(),
            scope.clear_local_history,
            scope.clock,
            Some(grant),
            scope.media_prefetch.clone(),
        );
        context.records = records;
        context.namespace = Some(namespace.to_owned());
        context.badge = scope.badge.clone();
        Ok(context)
    }

    pub(crate) fn has_migrations(&self) -> bool {
        !self.migrations.is_empty() || self.descriptors.iter().any(|d| !d.partitions.is_empty())
    }

    /// First rewrites each declared writable partition whose schema version increased,
    /// then applies the namespace's registered migrations above its recorded version, in
    /// order. A failure stops that namespace (the rewrite keeps its bookmark, a migration
    /// its last applied version) so the next login resumes it; migrations must therefore
    /// be idempotent. Other namespaces and the IM session continue.
    pub(crate) async fn run_migrations(&self, scope: &LifecycleScope) {
        let stores = &scope.stores;
        let mut namespaces: Vec<&str> = self
            .migrations
            .iter()
            .map(|m| m.namespace())
            .chain(
                self.descriptors
                    .iter()
                    .filter(|d| !d.partitions.is_empty())
                    .map(|d| d.namespace.as_str()),
            )
            .collect();
        namespaces.sort_unstable();
        namespaces.dedup();
        'namespaces: for namespace in namespaces {
            let Ok(context) = self.granted_context(namespace, scope) else {
                continue; // disabled or undeclared: nothing may write on its behalf
            };
            let declared = context
                .records
                .as_ref()
                .map(|r| r.declared.clone())
                .unwrap_or_default();
            for decl in declared
                .iter()
                .filter(|d| d.access == records::RecordAccess::Write)
            {
                let work = async {
                    let partition = context.partition(&decl.name).await?;
                    while !partition.migrate_step(256).await? {}
                    Ok::<_, CoreSdkError>(())
                };
                if let Some(reason) =
                    guarded(scope.clock, work, std::time::Duration::from_secs(30)).await
                {
                    tracing::warn!(target = "flare_sdk.extension", namespace, partition = %decl.name, reason = %reason, "extension partition rewrite stopped");
                    continue 'namespaces;
                }
            }
            let key = format!("extension.migration.{namespace}");
            let mut applied = match stores.cursors.get_raw(&key).await {
                Ok(value) => value.and_then(|v| v.parse::<u32>().ok()).unwrap_or(0),
                Err(err) => {
                    tracing::warn!(target = "flare_sdk.extension", namespace, error = %err, "migration version unreadable");
                    continue;
                }
            };
            let mut pending: Vec<_> = self
                .migrations
                .iter()
                .filter(|m| m.namespace() == namespace && m.version() > applied)
                .collect();
            pending.sort_by_key(|m| m.version());
            for migration in pending {
                let work = migration.migrate(&context);
                if let Some(reason) =
                    guarded(scope.clock, work, std::time::Duration::from_secs(30)).await
                {
                    tracing::warn!(target = "flare_sdk.extension", namespace, version = migration.version(), reason = %reason, "extension migration stopped");
                    break;
                }
                applied = migration.version();
                if let Err(err) = stores.cursors.save_raw(&key, &applied.to_string()).await {
                    tracing::warn!(target = "flare_sdk.extension", namespace, error = %err, "migration version not saved");
                    break;
                }
            }
        }
    }

    pub(crate) async fn notify_login(&self, scope: &LifecycleScope) -> Result<()> {
        self.notify(scope, LifecycleEvent::Login).await
    }
    pub(crate) async fn notify_connect(&self, scope: &LifecycleScope) -> Result<()> {
        self.notify(scope, LifecycleEvent::Connect).await
    }
    pub(crate) async fn notify_disconnect(&self, scope: &LifecycleScope) -> Result<()> {
        self.notify(scope, LifecycleEvent::Disconnect).await
    }
    pub(crate) async fn notify_logout(&self, scope: &LifecycleScope) -> Result<()> {
        self.notify(scope, LifecycleEvent::Logout).await
    }
}

/// Runs extension work with a timeout and panic guard; Some(reason) when it did not succeed.
async fn guarded(
    clock: &dyn crate::domain::link::port::Clock,
    work: impl std::future::Future<Output = Result<()>> + Send,
    limit: std::time::Duration,
) -> Option<String> {
    use futures::FutureExt;
    let work = std::panic::AssertUnwindSafe(work).catch_unwind();
    match crate::domain::link::port::timeout(clock, limit, work).await {
        Ok(Ok(Ok(()))) => None,
        Ok(Ok(Err(err))) => Some(err.to_string()),
        Ok(Err(_)) => Some("panicked".to_owned()),
        Err(_) => Some("timed out".to_owned()),
    }
}

#[derive(Clone, Copy)]
enum LifecycleEvent {
    Login,
    Connect,
    Disconnect,
    Logout,
}

/// Read/write view of core local state exposed to extensions.
///
/// This is intentionally narrower than `StoreProvider`: extensions can read
/// and project core model state, while core keeps repository ownership and
/// lifecycle invariants inside the SDK.
#[async_trait]
pub trait ExtensionStore: Send + Sync {
    async fn get_conversation(&self, conversation_id: &str) -> Result<Option<Conversation>>;

    /// Batch local conversation metadata for extension projections. Missing IDs are omitted.
    /// Consumers that need the current message preview use `get_conversation`.
    async fn get_conversation_snapshots(
        &self,
        conversation_ids: &[String],
    ) -> Result<Vec<Conversation>> {
        let mut rows = Vec::new();
        for id in conversation_ids {
            if let Some(row) = self.get_conversation(id).await? {
                rows.push(row);
            }
        }
        Ok(rows)
    }

    async fn list_conversations(&self) -> Result<Vec<Conversation>>;

    async fn save_conversation(&self, conversation: &Conversation) -> Result<()>;

    async fn save_conversations(&self, conversations: &[Conversation]) -> Result<()>;

    async fn delete_conversation(&self, conversation_id: &str) -> Result<()>;

    async fn messages_by_conversation(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>>;

    async fn save_messages(&self, messages: &[IMMessage]) -> Result<()>;

    async fn clear_history_boundary(
        &self,
        current_user_id: &str,
        conversation_id: &str,
        visibility: LocalConversationVisibility,
    ) -> Result<Option<LocalConversationClearResult>>;

    /// Reads the account-local deletion / membership-revocation tombstone for a conversation.
    async fn conversation_tombstone(
        &self,
        conversation_id: &str,
    ) -> Result<Option<crate::domain::ConversationTombstone>> {
        let _ = conversation_id;
        Ok(None)
    }

    /// Marks the current account's membership in `conversation_id` as revoked, blocking late
    /// inbound messages and stale projections from recreating a deleted conversation shell.
    async fn mark_conversation_membership_revoked(
        &self,
        current_user_id: &str,
        conversation_id: &str,
    ) -> Result<()> {
        let _ = (current_user_id, conversation_id);
        Ok(())
    }

    /// Clears a membership-revocation tombstone when membership is restored, returning the
    /// preserved visibility floor if one existed. Leaves user-initiated deletion tombstones intact.
    async fn clear_conversation_membership_revoked(
        &self,
        conversation_id: &str,
    ) -> Result<Option<u64>> {
        let _ = conversation_id;
        Ok(None)
    }

    async fn save_user_profiles(&self, profiles: &[UserProfile]) -> Result<()>;

    async fn apply_user_profile(&self, profile: &UserProfile) -> Result<Vec<String>>;

    /// The identity cache's profiles of [user_ids], by user id; a user it does not hold is left out.
    async fn get_user_profiles(&self, user_ids: &[String]) -> Result<HashMap<String, UserProfile>>;

    /// Stores what accounts are called inside conversations (group nicknames); an empty
    /// nickname clears one. Returns the conversations whose names may have changed, for
    /// the caller to publish as updated.
    async fn save_participant_display(
        &self,
        snapshots: &[crate::domain::ParticipantDisplaySnapshot],
    ) -> Result<Vec<String>> {
        let _ = snapshots;
        Ok(Vec::new())
    }

    /// Batch lookup of locally cached media file paths by cache key (file ID or stable public URL).
    async fn cached_media_paths(&self, keys: &[String]) -> Result<HashMap<String, String>> {
        let _ = keys;
        Ok(HashMap::new())
    }

    /// Non-blocking background prefetch of stable public media URLs into the local media cache.
    async fn prefetch_public_media(&self, urls: Vec<String>) -> Result<()> {
        let _ = urls;
        Ok(())
    }

    /// Removes cached entries for `keys` and allows subsequent prefetches for those keys to run.
    async fn invalidate_media_cache(&self, keys: &[String]) -> Result<()> {
        let _ = keys;
        Ok(())
    }
}

#[derive(Clone)]
pub struct ExtensionContext {
    store: Arc<dyn ExtensionStore>,
    bus: EventBus,
    records: Option<PartitionSource>,
    /// The namespace this context is granted to; `None` for an ungranted context.
    namespace: Option<String>,
    /// HTTP bound to the route of `namespace`.
    http: Option<crate::domain::config::port::ServiceHttp>,
    /// The app's foreground state as the host reports it.
    app_foreground: Option<tokio::sync::watch::Receiver<bool>>,
    /// The signed-in session's badge, for [`Self::set_badge_contribution`].
    badge: Option<Arc<dyn crate::domain::notification::port::BadgeContributions>>,
}

/// What a granted context needs to open its extension's declared partitions.
#[derive(Clone)]
pub(crate) struct PartitionSource {
    pub(crate) tasks: &'static dyn crate::domain::session::port::TaskSpawner,
    pub(crate) backend: Option<Arc<dyn records::RecordBackend>>,
    /// The account and namespace; `partition` is filled per open.
    pub(crate) scope: records::RecordScope,
    pub(crate) declared: Vec<records::PartitionDecl>,
    pub(crate) session: Arc<dyn crate::domain::session::port::SessionScope>,
    pub(crate) grant: ProjectionGrant,
}

impl ExtensionContext {
    pub fn new(store: Arc<dyn ExtensionStore>, bus: EventBus) -> Self {
        Self {
            store,
            bus,
            records: None,
            namespace: None,
            http: None,
            app_foreground: None,
            badge: None,
        }
    }

    pub(crate) fn with_app_foreground(
        mut self,
        app_foreground: tokio::sync::watch::Receiver<bool>,
    ) -> Self {
        self.app_foreground = Some(app_foreground);
        self
    }

    /// The app's foreground state (true in the foreground) as the host reports it through
    /// `lifecycle.set_app_state`; foreground until it reports otherwise. `changed().await`
    /// waits for the next change. `None` on a context not handed out by a client.
    pub fn app_foreground(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.app_foreground.clone()
    }

    pub(crate) fn with_http(mut self, http: crate::domain::config::port::ServiceHttp) -> Self {
        if let Some(source) = &self.records {
            self.http = Some(http.bound_to(&source.scope.namespace, source.session.clone()));
        }
        self
    }

    /// HTTP bound to this extension's namespace and account generation.
    pub fn http(&self) -> Result<&crate::domain::config::port::ServiceHttp> {
        let http = self.http.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "no HTTP route for this extension context",
            )
        })?;
        http.ensure_current()?;
        Ok(http)
    }

    /// Adds `count` pending items to the app icon badge under `key`, the caller's own opaque
    /// key (1 to 128 bytes; Core never reads it). Setting a key again replaces its count and 0
    /// removes it. Core adds every key's count to the unread total in `notification.badge` and in
    /// the badge base the device state reports to the server. The counts belong to the
    /// signed-in session: logging out or switching accounts clears them.
    pub fn set_badge_contribution(&self, key: &str, count: u32) -> Result<()> {
        self.badge
            .as_ref()
            .ok_or_else(|| {
                CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "this extension context has no signed-in session",
                )
            })?
            .set_badge_contribution(key, count)
    }

    /// The namespace this context was granted to.
    pub fn namespace(&self) -> Option<&str> {
        self.namespace.as_deref()
    }

    /// Publishes a derived event of this extension on the one event bus: bindings forward it
    /// to hosts as `extension.event` with `source` = the namespace. `event_type` is the
    /// extension's own name (`<namespace>.<module>.<fact>`); Core never interprets it.
    pub fn publish_event(
        &self,
        event_type: impl Into<String>,
        payload: &serde_json::Value,
    ) -> Result<()> {
        let namespace = self.namespace.as_deref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "extension events need a granted context",
            )
        })?;
        if let Some(source) = &self.records {
            if source.session.is_ended() {
                return Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "extension account retired",
                ));
            }
            if *source.grant.revoked.borrow() {
                return Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "extension grant revoked",
                ));
            }
        }
        let payload = serde_json::to_vec(payload).map_err(|e| {
            CoreSdkError::localized(ErrorCode::InvalidParameter, format!("event payload: {e}"))
        })?;
        self.bus
            .publish(SdkEvent::custom_extension(namespace, event_type, payload));
        Ok(())
    }

    /// Opens a partition this extension declared, on the account's record backend, with
    /// the declared schema and access. Its writes stop once the extension is disabled or
    /// the session ends. Opening a newer schema installs it and starts the rewrite Core
    /// finishes at login.
    pub async fn partition(&self, name: &str) -> Result<records::ExtensionPartition> {
        let source = self.records.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::NotConnected,
                "no account for extension partitions",
            )
        })?;
        let decl = source
            .declared
            .iter()
            .find(|d| d.name == name)
            .ok_or_else(|| {
                CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "undeclared extension partition",
                )
            })?;
        let backend = source.backend.clone().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "account store has no extension record backend",
            )
        })?;
        let mut scope = source.scope.clone();
        scope.partition = decl.name.clone();
        records::ExtensionPartition::open(
            backend,
            scope,
            decl.schema.clone(),
            source.session.clone(),
            decl.access,
            source.grant.clone(),
            source.tasks,
        )
        .await
    }

    /// A namespaced context: its writes stop once the extension is disabled, and
    /// disabling waits for writes already admitted.
    pub(crate) fn from_core_granted(
        stores: StorePorts,
        bus: EventBus,
        clear_local_history: ClearLocalHistory,
        clock: &'static dyn crate::domain::link::port::Clock,
        grant: Option<ProjectionGrant>,
        media_prefetch: Option<Arc<dyn crate::domain::PublicMediaPrefetch>>,
    ) -> Self {
        Self::new(
            Arc::new(CoreExtensionStore {
                stores,
                bus: bus.clone(),
                clear_local_history,
                clock,
                grant,
                media_prefetch,
            }),
            bus,
        )
    }

    pub fn store(&self) -> Arc<dyn ExtensionStore> {
        self.store.clone()
    }

    pub fn bus(&self) -> EventBus {
        self.bus.clone()
    }

    pub fn publish_conversation_updated(&self, conversation_id: impl Into<String>) {
        self.bus
            .publish(SdkEvent::Conversation(ConversationEvent::Updated {
                conversation_id: conversation_id.into(),
            }));
    }

    pub fn publish_conversation_deleted(&self, conversation_id: impl Into<String>) {
        self.bus
            .publish(SdkEvent::Conversation(ConversationEvent::Deleted {
                conversation_id: conversation_id.into(),
            }));
    }
}

#[derive(Clone)]
pub struct ExtensionLifecycleContext {
    extension_context: ExtensionContext,
    current_user_id: Option<String>,
}

/// The account a lifecycle event belongs to. Each hook receives a context granted to
/// its own namespace; a disabled extension's hooks are skipped.
#[derive(Clone)]
pub struct LifecycleScope {
    pub(crate) clock: &'static dyn crate::domain::link::port::Clock,
    pub(crate) tasks: &'static dyn crate::domain::session::port::TaskSpawner,
    pub(crate) stores: StorePorts,
    pub(crate) bus: EventBus,
    pub(crate) clear_local_history: ClearLocalHistory,
    pub(crate) current_user_id: Option<String>,
    /// The signed-in session partitions are opened for; None outside a session.
    pub(crate) records: Option<AccountRecords>,
    /// The session's badge contributions; None outside a session.
    pub(crate) badge: Option<Arc<dyn crate::domain::notification::port::BadgeContributions>>,
    /// The session's background public media prefetcher; None without a media cache.
    pub(crate) media_prefetch: Option<Arc<dyn crate::domain::PublicMediaPrefetch>>,
}

#[derive(Clone)]
pub(crate) struct AccountRecords {
    pub(crate) backend: Option<Arc<dyn records::RecordBackend>>,
    pub(crate) app: String,
    pub(crate) session: Arc<dyn crate::domain::session::port::SessionScope>,
}

impl LifecycleScope {
    pub(crate) fn current_user_id(&self) -> Option<&str> {
        self.current_user_id.as_deref()
    }
}

impl ExtensionLifecycleContext {
    pub(crate) fn new(
        extension_context: ExtensionContext,
        current_user_id: Option<String>,
    ) -> Self {
        Self {
            extension_context,
            current_user_id,
        }
    }

    pub fn extension_context(&self) -> &ExtensionContext {
        &self.extension_context
    }

    pub fn store(&self) -> Arc<dyn ExtensionStore> {
        self.extension_context.store()
    }

    pub fn bus(&self) -> EventBus {
        self.extension_context.bus()
    }

    /// See [`ExtensionContext::partition`].
    pub async fn partition(&self, name: &str) -> Result<records::ExtensionPartition> {
        self.extension_context.partition(name).await
    }

    pub fn current_user_id(&self) -> Option<&str> {
        self.current_user_id.as_deref()
    }
}

#[async_trait]
pub trait ExtensionLifecycle: Send + Sync {
    fn namespace(&self) -> &str;

    async fn on_login(&self, _context: &ExtensionLifecycleContext) -> Result<()> {
        Ok(())
    }

    async fn on_connect(&self, _context: &ExtensionLifecycleContext) -> Result<()> {
        Ok(())
    }

    /// Called when the SDK stops a started link. The account can remain active.
    async fn on_disconnect(&self, _context: &ExtensionLifecycleContext) -> Result<()> {
        Ok(())
    }

    async fn on_logout(&self, _context: &ExtensionLifecycleContext) -> Result<()> {
        Ok(())
    }
}

struct CoreExtensionStore {
    clock: &'static dyn crate::domain::link::port::Clock,
    stores: StorePorts,
    clear_local_history: ClearLocalHistory,
    /// 身份缓存与成员昵称写入后，告诉打开中的视图重读受影响的行。
    bus: EventBus,
    grant: Option<ProjectionGrant>,
    media_prefetch: Option<Arc<dyn crate::domain::PublicMediaPrefetch>>,
}

impl CoreExtensionStore {
    async fn in_write<T>(
        &self,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        let Some(grant) = &self.grant else {
            return self.in_account(operation).await;
        };
        let revoked =
            || CoreSdkError::localized(ErrorCode::NotConnected, "extension grant revoked");
        if *grant.revoked.borrow() {
            return Err(revoked());
        }
        let _admitted = grant.writes.read().await;
        if *grant.revoked.borrow() {
            return Err(revoked());
        }
        self.in_account(operation).await
    }

    async fn in_account<T>(
        &self,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        self.bus
            .lifetime()
            .until_retired(operation)
            .await
            .ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::NotConnected, "extension account retired")
            })?
    }
}

#[async_trait]
impl ExtensionStore for CoreExtensionStore {
    async fn get_conversation(&self, conversation_id: &str) -> Result<Option<Conversation>> {
        self.in_account(async { self.stores.conversations.get(conversation_id).await })
            .await
    }

    async fn get_conversation_snapshots(
        &self,
        conversation_ids: &[String],
    ) -> Result<Vec<Conversation>> {
        self.in_account(async {
            self.stores
                .conversations
                .get_stored_many(conversation_ids)
                .await
        })
        .await
    }

    async fn list_conversations(&self) -> Result<Vec<Conversation>> {
        self.in_account(async { self.stores.conversations.list().await })
            .await
    }

    async fn save_conversation(&self, conversation: &Conversation) -> Result<()> {
        self.in_write(async { self.stores.conversations.save_one(conversation).await })
            .await
    }

    async fn save_conversations(&self, conversations: &[Conversation]) -> Result<()> {
        self.in_write(async { self.stores.conversations.save_batch(conversations).await })
            .await
    }

    async fn delete_conversation(&self, conversation_id: &str) -> Result<()> {
        self.in_write(async {
            self.stores.conversations.delete(conversation_id).await?;
            let key = crate::domain::conversation_tombstone_key(conversation_id);
            if self.stores.cursors.get_raw(&key).await?.is_some() {
                self.stores.cursors.save_raw(&key, "").await?;
            }
            Ok(())
        })
        .await
    }

    async fn messages_by_conversation(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<IMMessage>> {
        self.in_account(async {
            self.stores
                .messages
                .get_by_conversation(conversation_id, before_seq, limit)
                .await
        })
        .await
    }

    async fn save_messages(&self, messages: &[IMMessage]) -> Result<()> {
        self.in_write(async { self.stores.messages.save_batch(messages).await })
            .await
    }

    async fn clear_history_boundary(
        &self,
        current_user_id: &str,
        conversation_id: &str,
        visibility: LocalConversationVisibility,
    ) -> Result<Option<LocalConversationClearResult>> {
        self.in_write(async {
            (self.clear_local_history)(
                &self.stores,
                self.clock,
                current_user_id,
                conversation_id,
                visibility,
            )
            .await
        })
        .await
    }

    async fn conversation_tombstone(
        &self,
        conversation_id: &str,
    ) -> Result<Option<crate::domain::ConversationTombstone>> {
        self.in_account(async {
            crate::domain::read_conversation_tombstone(
                self.stores.cursors.as_ref(),
                conversation_id,
            )
            .await
        })
        .await
    }

    async fn mark_conversation_membership_revoked(
        &self,
        _current_user_id: &str,
        conversation_id: &str,
    ) -> Result<()> {
        self.in_write(async {
            crate::domain::mark_conversation_membership_revoked(
                self.clock,
                self.stores.cursors.as_ref(),
                conversation_id,
            )
            .await?;
            Ok(())
        })
        .await
    }

    async fn clear_conversation_membership_revoked(
        &self,
        conversation_id: &str,
    ) -> Result<Option<u64>> {
        self.in_write(async {
            crate::domain::clear_conversation_membership_revoked(
                self.stores.cursors.as_ref(),
                conversation_id,
            )
            .await
        })
        .await
    }

    async fn save_user_profiles(&self, profiles: &[UserProfile]) -> Result<()> {
        self.in_write(async {
            storage::save_core_profiles(&self.stores, profiles).await?;
            self.bus.publish_name_change(NameChange::users(
                profiles.iter().map(|profile| profile.user_id.as_str()),
            ));
            Ok(())
        })
        .await
    }

    async fn apply_user_profile(&self, profile: &UserProfile) -> Result<Vec<String>> {
        self.in_write(async {
            let affected = storage::apply_core_profile(&self.stores, profile).await?;
            self.bus
                .publish_name_change(NameChange::users([profile.user_id.as_str()]));
            Ok(affected)
        })
        .await
    }

    async fn get_user_profiles(&self, user_ids: &[String]) -> Result<HashMap<String, UserProfile>> {
        self.in_account(async {
            storage::profile_reader(self.stores.user_profiles_reader.as_ref())
                .get_many(user_ids)
                .await
        })
        .await
    }

    async fn save_participant_display(
        &self,
        snapshots: &[crate::domain::ParticipantDisplaySnapshot],
    ) -> Result<Vec<String>> {
        self.in_write(async {
            let changed =
                storage::apply_participant_display(self.stores.conversations.as_ref(), snapshots)
                    .await?;
            self.bus
                .publish_name_change(NameChange::written_member_nicknames(snapshots, &changed));
            Ok(changed)
        })
        .await
    }

    async fn cached_media_paths(&self, keys: &[String]) -> Result<HashMap<String, String>> {
        self.in_account(async {
            let Some(cache) = &self.stores.media_cache_store else {
                return Ok(HashMap::new());
            };
            let mut lookup = keys
                .iter()
                .map(|key| key.trim())
                .filter(|key| !key.is_empty())
                .collect::<Vec<_>>();
            lookup.sort_unstable();
            lookup.dedup();
            if lookup.is_empty() {
                return Ok(HashMap::new());
            }
            cache.cached_file_paths(&lookup).await
        })
        .await
    }

    async fn prefetch_public_media(&self, urls: Vec<String>) -> Result<()> {
        self.in_account(async {
            if let Some(prefetch) = &self.media_prefetch {
                prefetch.prefetch_public_media(urls);
            }
            Ok(())
        })
        .await
    }

    async fn invalidate_media_cache(&self, keys: &[String]) -> Result<()> {
        self.in_write(async {
            for key in keys {
                let key = key.trim();
                if key.is_empty() {
                    continue;
                }
                if let Some(invalidator) = &self.stores.media_cache_invalidation {
                    invalidator.invalidate(key).await?;
                } else if let Some(cache) = &self.stores.media_cache_store {
                    cache.remove(key).await?;
                }
            }
            if let Some(prefetch) = &self.media_prefetch {
                prefetch.forget_public_media(keys);
            }
            Ok(())
        })
        .await
    }
}

#[async_trait]
pub trait ProfileProvider: Send + Sync {
    fn namespace(&self) -> &str;

    async fn get_profile(&self, user_id: &str) -> Result<Option<UserProfile>>;

    async fn get_profiles(&self, user_ids: &[String]) -> Result<Vec<UserProfile>> {
        let mut profiles = Vec::new();
        for user_id in user_ids {
            if let Some(profile) = self.get_profile(user_id).await? {
                profiles.push(profile);
            }
        }
        Ok(profiles)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionContent {
    pub content_type: String,
    pub payload: Vec<u8>,
    pub attributes: std::collections::HashMap<String, String>,
}

pub trait ContentCodec: Send + Sync {
    fn namespace(&self) -> &str;
    fn content_type(&self) -> &str;
    fn encode(&self, content: &ExtensionContent) -> Result<Vec<u8>>;
    fn decode(&self, payload: &[u8]) -> Result<ExtensionContent>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConversationProjectionReport {
    pub upserted: usize,
    pub deleted: usize,
}

#[async_trait]
pub trait ConversationProjectionSource: Send + Sync {
    fn namespace(&self) -> &str;

    async fn project(&self, context: &ExtensionContext) -> Result<ConversationProjectionReport>;
}

#[async_trait]
pub trait ExtensionMigration: Send + Sync {
    fn namespace(&self) -> &str;
    fn version(&self) -> u32;

    async fn migrate(&self, context: &ExtensionContext) -> Result<()>;
}

#[cfg(test)]
#[path = "../../tests/unit/extension/mod/tests.rs"]
mod tests;
