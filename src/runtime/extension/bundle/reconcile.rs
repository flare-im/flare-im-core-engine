//! Bundle session reconciliation, gentle background update notifications
//! (`bundle.update_ready`), and foreground-preemptible background prefetch.

use std::collections::BTreeSet;

use flare_im_plugin_sdk_protocol::bridge::{BridgeEvent, BridgeGrant};
use flare_im_plugin_sdk_protocol::bundle::WebBundleDecl;
use flare_im_plugin_sdk_protocol::ui::UiCatalog;
use serde_json::{Value, json};

use crate::error::Result;
use crate::extension::capability::bundle::events::{self, ReconcileDecision};
use crate::runtime::executor::spawn_background;

use super::{BundleBridge, BundleHost, invalid, offered_entry, prefetch_request, revoke_name};

impl BundleBridge {
    #[inline(never)]
    pub(crate) async fn prefetch(&self, host: &dyn BundleHost, request: Value) -> Result<Value> {
        let (wifi, idle) = prefetch_request(request).ok_or_else(invalid)?;
        if !wifi || !idle || host.plugin_client().descriptor.bundle.is_none() {
            return Ok(json!({ "fetched": 0 }));
        }
        self.prefetch_entry_bundles(host).await
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn prefetch_entry_bundles(&self, host: &dyn BundleHost) -> Result<Value> {
        let catalog = host.catalog().await?;
        let fetched = self
            .prefetch_list(events::prefetch_candidates(&catalog))
            .await;
        Ok(json!({ "fetched": fetched }))
    }

    #[cfg(target_arch = "wasm32")]
    async fn prefetch_entry_bundles(&self, _host: &dyn BundleHost) -> Result<Value> {
        Ok(json!({ "fetched": 0 }))
    }

    /// Runs a background incremental prefetch for newly introduced or updated
    /// candidate bundles, optionally waiting `initial_delay` (e.g. cold login
    /// buffer) and yielding whenever a foreground open needs the network.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn spawn_incremental_prefetch(
        &self,
        candidates: Vec<(String, WebBundleDecl)>,
        initial_delay: Option<std::time::Duration>,
    ) {
        if candidates.is_empty() || self.plugin_host.bundles.delivery_arc().is_none() {
            return;
        }
        let bridge = self.clone();
        spawn_background(async move {
            let bus = bridge.bus.clone();
            let work = async move {
                if let Some(delay) = initial_delay {
                    crate::runtime::executor::delay(delay).await;
                    if !bridge
                        .plugin_host
                        .bundles
                        .choices
                        .allows_background_prefetch()
                    {
                        return 0;
                    }
                }
                bridge.prefetch_list(candidates).await
            };
            if let Some(bus) = &bus {
                let _ = bus.lifetime().until_retired(work).await;
            } else {
                let _ = work.await;
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn spawn_incremental_prefetch(
        &self,
        _candidates: Vec<(String, WebBundleDecl)>,
        _initial_delay: Option<std::time::Duration>,
    ) {
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn prefetch_list(&self, candidates: Vec<(String, WebBundleDecl)>) -> usize {
        let Some(delivery) = self.plugin_host.bundles.delivery_arc() else {
            return 0;
        };
        let gate = std::sync::Arc::clone(&self.plugin_host.bundles.foreground_gate);
        let mut fetched = 0;
        for (_, entry) in candidates {
            gate.wait_until_idle().await;
            if matches!(delivery.prefetch(&entry).await, Ok(true)) {
                fetched += 1;
            }
        }
        fetched
    }

    /// After a successful catalog read: close disabled/withdrawn pages,
    /// silently download routine updates and announce `bundle.update_ready`
    /// without killing open pages, notify `catalog.changed`, and update
    /// referenced digests in the cache.
    pub(crate) fn reconcile(&self, catalog: &UiCatalog) {
        self.flows.reconcile(catalog);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(delivery) = self.plugin_host.bundles.delivery() {
            delivery.mark_referenced(&events::referenced_digests(catalog));
        }
        let sessions = &self.plugin_host.bundles.sessions;
        if sessions.is_empty() {
            return;
        }
        let mut revoked = Vec::new();
        let mut updates = Vec::new();
        for (session_id, action) in
            sessions.each(
                |session| match events::reconcile_decision(&session.context, catalog) {
                    ReconcileDecision::Revoke(reason) => {
                        let envelope = session.revoke(reason);
                        Some(SessionReconcile::Revoke(reason, envelope))
                    }
                    ReconcileDecision::Keep => {
                        refresh_session_grant(session, catalog);
                        None
                    }
                    ReconcileDecision::UpdateAvailable {
                        plugin_id,
                        version,
                        entry,
                    } => {
                        refresh_session_grant(session, catalog);
                        session.begin_update_download(&entry.sha256).then(|| {
                            SessionReconcile::Update(
                                plugin_id.to_owned(),
                                version.to_owned(),
                                entry.clone(),
                            )
                        })
                    }
                },
            )
        {
            match action {
                SessionReconcile::Revoke(reason, envelope) => {
                    revoked.push((session_id, reason, envelope));
                }
                SessionReconcile::Update(plugin_id, version, entry) => {
                    updates.push((session_id, plugin_id, version, entry));
                }
            }
        }
        for (session_id, reason, envelope) in revoked {
            if let Some(session) = sessions.remove(&session_id) {
                self.ended(&session, envelope.as_ref(), revoke_name(reason));
            }
        }
        for (session_id, plugin_id, version, entry) in updates {
            self.schedule_update_download(session_id, plugin_id, version, entry);
        }
        let changed = serde_json::to_string(&events::catalog_changed()).unwrap_or_default();
        for (session_id, ()) in sessions.each(|session| {
            session
                .subscribed(BridgeEvent::CatalogChanged)
                .then_some(())
        }) {
            self.emit_bundle(&session_id, Some(changed.clone()), None);
        }
    }

    /// Silently fetches `entry` in the background and emits `bundle.update_ready`
    /// to `session_id` once verified and ready for refresh.
    pub(super) fn schedule_update_download(
        &self,
        session_id: String,
        plugin_id: String,
        version: String,
        entry: WebBundleDecl,
    ) {
        let bridge = self.clone();
        spawn_background(async move {
            let work = bridge.download_and_announce_update(session_id, plugin_id, version, entry);
            if let Some(bus) = &bridge.bus {
                let _ = bus.lifetime().until_retired(work).await;
            } else {
                work.await;
            }
        });
    }

    async fn download_and_announce_update(
        &self,
        session_id: String,
        plugin_id: String,
        version: String,
        entry: WebBundleDecl,
    ) {
        let ready = self.prepare_update_bundle(&entry).await;
        let sessions = &self.plugin_host.bundles.sessions;
        if !ready {
            sessions.with(&session_id, |s| s.clear_pending_update(&entry.sha256));
            return;
        }
        let should_emit = sessions
            .with(&session_id, |s| s.finish_update_ready(&entry.sha256))
            .unwrap_or(false);
        if should_emit {
            let envelope =
                events::bundle_update_ready(&plugin_id, &entry.id, &version, &entry.sha256);
            if let Ok(encoded) = serde_json::to_string(&envelope) {
                self.emit_bundle(&session_id, Some(encoded), None);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn prepare_update_bundle(&self, entry: &WebBundleDecl) -> bool {
        let Some(delivery) = self.plugin_host.bundles.delivery_arc() else {
            return false;
        };
        delivery.prefetch(entry).await.is_ok()
    }

    #[cfg(target_arch = "wasm32")]
    async fn prepare_update_bundle(&self, entry: &WebBundleDecl) -> bool {
        self.locate_bundle(entry).await.is_ok()
    }
}

enum SessionReconcile {
    Revoke(
        flare_im_plugin_sdk_protocol::bridge::RevokeReason,
        Option<flare_im_plugin_sdk_protocol::bridge::BridgeEnvelope>,
    ),
    Update(String, String, WebBundleDecl),
}

fn refresh_session_grant(
    session: &mut crate::extension::capability::bundle::broker::BridgeSession,
    catalog: &UiCatalog,
) {
    if let Some((plugin, _, entry)) = offered_entry(
        catalog,
        &session.context.plugin_id,
        &session.context.contribution_id,
    ) && let Some(manifest) = &session.manifest
    {
        if session.errors.as_ref() != plugin.errors.as_slice() {
            session.errors = plugin.errors.clone().into();
        }
        let grant = BridgeGrant::new(manifest, entry, plugin, &BTreeSet::new());
        session.replace_http_grant(grant);
    }
}
