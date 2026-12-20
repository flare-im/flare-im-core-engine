//! The account's local plugin entries and their single-flight refresh worker.

use std::sync::{Arc, MutexGuard, PoisonError};

use flare_im_plugin_sdk_protocol::ui::UiCatalog;

use super::CapabilityApi;
use super::catalog_record::{CatalogRecord, CatalogRecords};
use super::entry_availability::EntryAvailability;
use crate::events::{PluginEvent, SdkEvent};
use crate::runtime::executor::{now_millis, spawn_background};

pub(super) const CATALOG_RECHECK_MS: u64 = 10 * 60 * 1_000;
/// On fast link resume (`LinkUp::Resumed`), recheck if catalog is older than 60s.
pub(super) const CATALOG_RESUME_STALE_MS: u64 = 60 * 1_000;
/// Maximum age of a local catalog snapshot eligible for SWR bundle instant open.
pub(super) const LOCAL_CATALOG_SWR_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1_000;
/// Idle buffer before cold-login initial bundle prefetch starts (design §4.3.3).
const FIRST_LOGIN_PREFETCH_DELAY: std::time::Duration = std::time::Duration::from_secs(3);

pub(super) struct CatalogSnapshot {
    pub catalog: UiCatalog,
    pub availability: Arc<EntryAvailability>,
    record: Arc<CatalogRecord>,
}

impl CatalogSnapshot {
    fn new(catalog: UiCatalog, record: Arc<CatalogRecord>) -> Self {
        Self {
            catalog,
            availability: Arc::default(),
            record,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RefreshCatalog {
    IfStale,
    Forced,
    Notice,
}

#[derive(Default)]
pub(super) struct CatalogProjection {
    snapshot: Option<Arc<CatalogSnapshot>>,
    checked_at_ms: Option<u64>,
    user: Option<String>,
    running: bool,
    pending: Option<RefreshCatalog>,
    retired: bool,
}

impl CatalogProjection {
    fn needs_check(&self, now: u64, threshold_ms: u64) -> bool {
        self.checked_at_ms
            .is_none_or(|at| now.saturating_sub(at) > threshold_ms)
    }
}

impl CapabilityApi {
    pub(super) fn projection(&self) -> MutexGuard<'_, CatalogProjection> {
        self.catalog_projection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn with_catalog_records(
        mut self,
        records: Option<Arc<dyn crate::extension::records::RecordBackend>>,
    ) -> Self {
        self.flow_records = records.as_ref().map(|backend| {
            crate::runtime::extension::bundle::flows::FlowRecords::new(backend.clone())
        });
        self.catalog_records =
            records.map(|backend| CatalogRecords::new(backend, self.default_app_id.clone()));
        self
    }

    /// Warm the projection while opening account storage, before exposing account handles.
    pub(crate) async fn load_catalog_projection(&self, user: &str) {
        let loaded = match &self.catalog_records {
            Some(records) => records.load(user).await,
            None => Ok(None),
        };
        let parsed = match loaded {
            Ok(Some(record)) => {
                let catalog = crate::extension::capability::ui::parse_catalog(
                    &record.raw,
                    &self.plugin_client().vocabulary,
                )
                .filter(|catalog| {
                    catalog.app_id == self.default_app_id && catalog.plugins.len() <= 128
                });
                catalog.map(|catalog| {
                    (
                        record.read_at_ms,
                        CatalogSnapshot::new(catalog, Arc::new(record)),
                    )
                })
            }
            Ok(None) => None,
            Err(error) => {
                tracing::warn!(target: "flare_sdk.plugin", %error, "could not load local plugin catalog");
                None
            }
        };
        let mut projection = self.projection();
        if !projection.retired {
            projection.user = Some(user.to_owned());
            if let Some((at, snapshot)) = parsed {
                projection.snapshot = Some(Arc::new(snapshot));
                projection.checked_at_ms = Some(at);
            }
        }
    }

    pub(crate) fn drop_catalog_projection(&self) {
        *self.projection() = CatalogProjection {
            retired: true,
            ..Default::default()
        };
    }

    pub(super) fn listing_catalog(&self, user: &str) -> Option<Arc<CatalogSnapshot>> {
        let snapshot = self.local_catalog(user);
        self.schedule_catalog_refresh(user, RefreshCatalog::IfStale);
        snapshot
    }

    /// The account's local catalog as last read, without checking it again.
    pub(super) fn local_catalog(&self, user: &str) -> Option<Arc<CatalogSnapshot>> {
        let projection = self.projection();
        projection
            .snapshot
            .as_ref()
            .filter(|_| projection.user.as_deref() == Some(user))
            .cloned()
    }

    /// Local catalog eligible for SWR instant bundle open (same user, within grace age).
    pub(super) fn local_catalog_for_swr(&self, user: &str) -> Option<UiCatalog> {
        let projection = self.projection();
        if projection.retired || projection.user.as_deref() != Some(user) {
            return None;
        }
        let now = now_millis();
        if projection
            .checked_at_ms
            .is_none_or(|at| now.saturating_sub(at) > LOCAL_CATALOG_SWR_MAX_AGE_MS)
        {
            return None;
        }
        projection
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.catalog.clone())
    }

    pub(crate) fn refresh_catalog_on_connection(&self, user: &str) {
        self.schedule_catalog_refresh(user, RefreshCatalog::Forced);
    }

    /// Non-blocking refresh on `LinkUp::Resumed` when the local catalog is stale (> 60s).
    pub(crate) fn refresh_catalog_on_resume(&self, user: &str) {
        self.schedule_catalog_refresh_with_threshold(
            user,
            RefreshCatalog::IfStale,
            CATALOG_RESUME_STALE_MS,
        );
    }

    /// Background SWR catalog revalidation after an instant local bundle open.
    pub(super) fn revalidate_catalog_in_background(&self, user: &str) {
        self.schedule_catalog_refresh(user, RefreshCatalog::Notice);
    }

    pub(super) async fn refresh_invalidated_catalog(&self, reason: RefreshCatalog) {
        if let Ok(Some(user)) = self.session_guard.capture_user().await {
            self.schedule_catalog_refresh(&user, reason);
        }
    }

    fn schedule_catalog_refresh(&self, user: &str, reason: RefreshCatalog) {
        self.schedule_catalog_refresh_with_threshold(user, reason, CATALOG_RECHECK_MS);
    }

    fn schedule_catalog_refresh_with_threshold(
        &self,
        user: &str,
        reason: RefreshCatalog,
        stale_threshold_ms: u64,
    ) {
        {
            let mut projection = self.projection();
            if projection.retired
                || projection
                    .user
                    .as_deref()
                    .is_some_and(|owner| owner != user)
                || (reason == RefreshCatalog::IfStale
                    && !projection.needs_check(now_millis(), stale_threshold_ms))
            {
                return;
            }
            if projection.running {
                if reason != RefreshCatalog::IfStale {
                    projection.pending = projection.pending.max(Some(reason));
                }
                return;
            }
            projection.user = Some(user.to_owned());
            projection.running = true;
        }
        let api = self.clone();
        let user = user.to_owned();
        spawn_background(async move {
            let refresh = api.refresh_catalog(user, reason);
            if let Some(bus) = &api.bus {
                bus.lifetime().until_retired(refresh).await;
            } else {
                refresh.await;
            }
        });
    }

    async fn refresh_catalog(&self, user: String, mut reason: RefreshCatalog) {
        loop {
            let result = self.check_catalog(&user, reason).await;
            if let Err(error) = result {
                tracing::debug!(target: "flare_sdk.plugin", %error, "plugin catalog refresh failed");
            }
            let mut projection = self.projection();
            match projection.pending.take() {
                Some(pending) if !projection.retired => reason = pending,
                _ => {
                    projection.running = false;
                    return;
                }
            }
        }
    }

    async fn check_catalog(&self, user: &str, _reason: RefreshCatalog) -> crate::error::Result<()> {
        let generation = self.catalog_flight.generation();
        let (raw, catalog) = self.request_plugin_ui_catalog(user).await?;
        self.session_guard.ensure_unchanged(Some(user)).await?;
        if catalog.app_id != self.default_app_id {
            return Err(crate::error::CoreSdkError::system(
                "plugin catalog app mismatch",
            ));
        }
        let record = Arc::new(CatalogRecord::new(raw, now_millis()));
        // Any valid fresh authorization response (notice, reconnect, or resume)
        // revalidates open bundles so revocations and updates converge promptly.
        let bundle_catalog = i64::try_from(record.read_at_ms)
            .is_ok_and(|now| catalog.valid_until_ms > now)
            .then(|| catalog.clone());
        let (digest_changed, had_previous, old_digests) = {
            let mut projection = self.projection();
            if projection.retired || self.catalog_flight.generation() != generation {
                return Ok(());
            }
            if projection
                .snapshot
                .as_ref()
                .is_some_and(|old| catalog.version < old.catalog.version)
            {
                tracing::debug!(
                    target: "flare_sdk.plugin",
                    incoming_version = catalog.version,
                    current_version = projection
                        .snapshot
                        .as_ref()
                        .map(|old| old.catalog.version)
                        .unwrap_or(0),
                    "ignoring out-of-order older plugin catalog"
                );
                return Ok(());
            }
            let had_previous = projection.snapshot.is_some();
            let old_digests = projection
                .snapshot
                .as_ref()
                .map(|old| {
                    crate::extension::capability::bundle::events::referenced_digests(&old.catalog)
                })
                .unwrap_or_default();
            projection.checked_at_ms = Some(record.read_at_ms);
            let digest_changed = projection
                .snapshot
                .as_ref()
                .is_none_or(|old| old.record.digest != record.digest);
            if digest_changed
                || projection
                    .snapshot
                    .as_ref()
                    .is_some_and(|old| old.catalog != catalog)
            {
                let mut snapshot = CatalogSnapshot::new(catalog.clone(), Arc::clone(&record));
                if !digest_changed && let Some(old) = &projection.snapshot {
                    snapshot.availability = Arc::clone(&old.availability);
                }
                projection.snapshot = Some(Arc::new(snapshot));
            }
            (digest_changed, had_previous, old_digests)
        };
        if let Some(catalog) = bundle_catalog {
            self.reconcile_bundle_sessions(&catalog);
        }
        if digest_changed
            && let Some(records) = &self.catalog_records
            && let Err(error) = records.save(user, &record).await
        {
            tracing::warn!(target: "flare_sdk.plugin", %error, "could not persist plugin catalog");
        }
        if digest_changed {
            if let Some(previews) = &self.card_previews {
                previews.on_catalog_changed();
            }
            self.publish_catalog_changed(catalog.version);
            let incremental: Vec<_> =
                crate::extension::capability::bundle::events::prefetch_candidates(&catalog)
                    .into_iter()
                    .filter(|(_, entry)| !old_digests.contains(&entry.sha256))
                    .collect();
            if !incremental.is_empty() {
                let initial_delay = (!had_previous).then_some(FIRST_LOGIN_PREFETCH_DELAY);
                self.spawn_incremental_bundle_prefetch(incremental, initial_delay);
            }
        }
        Ok(())
    }

    pub(super) fn current_catalog(&self, snapshot: &Arc<CatalogSnapshot>) -> bool {
        self.projection()
            .snapshot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, snapshot))
    }

    pub(super) fn publish_catalog_changed(&self, version: u64) {
        if let Some(bus) = &self.bus
            && !bus.lifetime().retired()
        {
            bus.publish(SdkEvent::Plugin(PluginEvent::CatalogChanged {
                version: version.to_string(),
            }));
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/catalog_projection_tests.rs"]
mod tests;
