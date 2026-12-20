//! What reaches an open bundle besides answers: the events it subscribed to
//! (`theme.changed`, `locale.changed`, `visibility.changed`,
//! `catalog.changed`, `entity.state`) and `lifecycle.revoked` when the catalog
//! stops serving what it opened. Also what a successful catalog read means
//! for the cache: which digests are still named, and which entry bundles are
//! worth fetching ahead on Wi-Fi.
use std::collections::BTreeSet;

use flare_im_plugin_sdk_protocol::bridge::{
    BRIDGE_VERSION, BridgeEnvelope, BridgeEvent, BridgeMessageType, BridgeTheme,
    EntityStatePayload, LocaleChangedPayload, RevokeReason, VisibilityChangedPayload,
};
use flare_im_plugin_sdk_protocol::bundle::WebBundleDecl;
use flare_im_plugin_sdk_protocol::manifest::UiContributionKind;
use flare_im_plugin_sdk_protocol::state::SharedState;
use flare_im_plugin_sdk_protocol::ui::{ClientPlugin, UiActionTarget, UiCatalog};
use serde_json::{Value, json};

use super::broker::SessionContext;

/// Bridge event emitted when a routine new bundle version has been verified and
/// downloaded in the background so the host can show a gentle refresh banner.
pub const BUNDLE_UPDATE_READY_EVENT: &str = "bundle.update_ready";
/// Maximum number of bundles prefetched in one background batch.
pub const MAX_PREFETCH_BUNDLES: usize = 8;
/// Maximum total declared `.fwb` bytes prefetched in one background batch (16 MiB).
pub const MAX_PREFETCH_BYTES: u64 = 16 * 1024 * 1024;

/// An event the host reports (`plugin_bundle_host_event`): the theme, the
/// language or whether the page is visible changed.
pub fn host_event(event: &str, payload: &Value) -> Option<(BridgeEvent, Value)> {
    let topic = BridgeEvent::parse(event)?;
    let payload = match topic {
        BridgeEvent::ThemeChanged => {
            serde_json::to_value(BridgeTheme::read(payload.clone())?).ok()?
        }
        BridgeEvent::LocaleChanged => {
            json!({ "locale": LocaleChangedPayload::read(payload.clone())?.locale })
        }
        BridgeEvent::VisibilityChanged => {
            json!({ "visible": VisibilityChangedPayload::read(payload.clone())?.visible })
        }
        // These events are issued by the engine.
        BridgeEvent::CatalogChanged
        | BridgeEvent::LifecycleRevoked
        | BridgeEvent::EntityState
        | BridgeEvent::FlowResult => {
            return None;
        }
    };
    Some((topic, payload))
}

pub fn envelope(topic: BridgeEvent, payload: Value) -> BridgeEnvelope {
    BridgeEnvelope::event(topic, payload)
}

pub fn catalog_changed() -> BridgeEnvelope {
    envelope(BridgeEvent::CatalogChanged, json!({}))
}

/// Bridge event informing an open bundle page and its host that a newer bundle
/// version is locally verified and ready for a user-initiated refresh.
pub fn bundle_update_ready(
    plugin_id: &str,
    bundle_id: &str,
    version: &str,
    sha256: &str,
) -> BridgeEnvelope {
    BridgeEnvelope {
        bridge: BRIDGE_VERSION,
        id: None,
        kind: BridgeMessageType::Event,
        method: None,
        params: None,
        command_id: None,
        result: None,
        error: None,
        event: Some(BUNDLE_UPDATE_READY_EVENT.to_owned()),
        payload: Some(json!({
            "pluginId": plugin_id,
            "bundleId": bundle_id,
            "version": version,
            "sha256": sha256,
            "digest": format!("sha256:{sha256}"),
        })),
    }
}

/// The `entity.state` event of a card's shared state, for a session of the
/// plugin that posted the card in the session's conversation.
pub fn entity_state(
    context: &SessionContext,
    card_plugin: &str,
    conversation_id: &str,
    state: &SharedState,
) -> Option<BridgeEnvelope> {
    (context.plugin_id == card_plugin
        && context.conversation_id.as_deref() == Some(conversation_id))
    .then(|| {
        envelope(
            BridgeEvent::EntityState,
            serde_json::to_value(EntityStatePayload {
                entity: state.entity.clone(),
                version: state.version,
                values: state.values.clone(),
            })
            .unwrap_or_default(),
        )
    })
}

/// How an open bundle session reconciles against a newly fetched [`UiCatalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileDecision<'a> {
    /// Same plugin version and bundle digest; keep running.
    Keep,
    /// Routine update to a newer digest/version; keep running, silently fetch,
    /// then emit `bundle.update_ready`.
    UpdateAvailable {
        plugin_id: &'a str,
        version: &'a str,
        entry: &'a WebBundleDecl,
    },
    /// Plugin disabled/suspended or bundle withdrawn; revoke and close immediately.
    Revoke(RevokeReason),
}

/// Classifies what a fresh `catalog` means for an open session `context`.
/// Routine bundle/version replacements never revoke an open page.
pub fn reconcile_decision<'a>(
    context: &SessionContext,
    catalog: &'a UiCatalog,
) -> ReconcileDecision<'a> {
    let Some(plugin) = catalog
        .plugins
        .iter()
        .find(|plugin| plugin.plugin_id == context.plugin_id)
    else {
        return ReconcileDecision::Revoke(RevokeReason::Disabled);
    };
    let Some(bundle_ref) = plugin
        .extensions
        .contributions
        .iter()
        .find(|contribution| contribution.id == context.contribution_id)
        .and_then(|contribution| contribution.bundle.as_ref())
    else {
        return ReconcileDecision::Revoke(RevokeReason::Withdrawn);
    };
    let Some(entry) = plugin
        .extensions
        .web_bundle(&bundle_ref.id)
        .filter(|entry| entry.validate_catalog().is_ok())
    else {
        return ReconcileDecision::Revoke(RevokeReason::Withdrawn);
    };
    if entry.id != context.bundle_id
        || entry.sha256 != context.sha256
        || plugin.version != context.plugin_version
    {
        return ReconcileDecision::UpdateAvailable {
            plugin_id: &plugin.plugin_id,
            version: &plugin.version,
            entry,
        };
    }
    ReconcileDecision::Keep
}

/// Why `catalog` must immediately close what `context` opened, or `None` when
/// the session stays open (including routine version/digest updates).
pub fn revocation(context: &SessionContext, catalog: &UiCatalog) -> Option<RevokeReason> {
    match reconcile_decision(context, catalog) {
        ReconcileDecision::Revoke(reason) => Some(reason),
        ReconcileDecision::Keep | ReconcileDecision::UpdateAvailable { .. } => None,
    }
}

/// The digests a catalog names: the cache keeps these.
pub fn referenced_digests(catalog: &UiCatalog) -> BTreeSet<String> {
    catalog
        .plugins
        .iter()
        .flat_map(|plugin| plugin.extensions.web_bundles.iter())
        .map(|bundle| bundle.sha256.clone())
        .collect()
}

fn push_prefetch_candidate(
    out: &mut Vec<(String, WebBundleDecl)>,
    seen_digests: &mut BTreeSet<String>,
    total_bytes: &mut u64,
    plugin_id: &str,
    bundle: &WebBundleDecl,
) {
    if out.len() >= MAX_PREFETCH_BUNDLES
        || bundle.validate_catalog().is_err()
        || seen_digests.contains(&bundle.sha256)
        || total_bytes.saturating_add(bundle.size) > MAX_PREFETCH_BYTES
    {
        return;
    }
    seen_digests.insert(bundle.sha256.clone());
    *total_bytes = total_bytes.saturating_add(bundle.size);
    out.push((plugin_id.to_owned(), bundle.clone()));
}

fn entry_direct_bundles<'a>(
    plugin: &'a ClientPlugin,
    catalog: &'a UiCatalog,
) -> Vec<(&'a str, &'a WebBundleDecl)> {
    let mut direct = Vec::new();
    let mut target_pages: BTreeSet<(&str, &str)> = BTreeSet::new();
    for contribution in &plugin.extensions.contributions {
        if !matches!(
            contribution.kind,
            UiContributionKind::AccountEntry | UiContributionKind::ComposerAction
        ) {
            continue;
        }
        if let Some(bundle_ref) = &contribution.bundle
            && let Some(bundle) = plugin.extensions.web_bundle(&bundle_ref.id)
        {
            direct.push((plugin.plugin_id.as_str(), bundle));
        }
        for action in &contribution.schema.actions {
            if let UiActionTarget::Page { page, plugin_id } = &action.target {
                let target_plugin = plugin_id.as_deref().unwrap_or(plugin.plugin_id.as_str());
                target_pages.insert((target_plugin, page.as_str()));
            }
        }
    }
    for (target_plugin_id, page_id) in target_pages {
        let Some(target_plugin) = catalog
            .plugins
            .iter()
            .find(|candidate| candidate.plugin_id == target_plugin_id)
        else {
            continue;
        };
        if let Some(bundle_ref) = target_plugin
            .extensions
            .contributions
            .iter()
            .find(|c| c.kind == UiContributionKind::Page && c.id == page_id)
            .and_then(|c| c.bundle.as_ref())
            && let Some(bundle) = target_plugin.extensions.web_bundle(&bundle_ref.id)
        {
            direct.push((target_plugin.plugin_id.as_str(), bundle));
        }
    }
    direct
}

/// Bundles worth fetching ahead (design 8.3 + B-05 Wave 1): entry bundles for
/// `AccountEntry` / `ComposerAction`, plus same-plugin associated bundles
/// (detail/sub-page) and bundles of declared `navigation_targets`, capped at
/// [`MAX_PREFETCH_BUNDLES`] and [`MAX_PREFETCH_BYTES`].
pub fn prefetch_candidates(catalog: &UiCatalog) -> Vec<(String, WebBundleDecl)> {
    let entry_plugins: Vec<&ClientPlugin> = catalog
        .plugins
        .iter()
        .filter(|plugin| {
            plugin.extensions.contributions.iter().any(|c| {
                matches!(
                    c.kind,
                    UiContributionKind::AccountEntry | UiContributionKind::ComposerAction
                )
            })
        })
        .collect();
    let mut out = Vec::new();
    let mut seen_digests = BTreeSet::new();
    let mut total_bytes = 0u64;

    // Tier 0a: direct entry bundles first.
    for plugin in &entry_plugins {
        for (plugin_id, bundle) in entry_direct_bundles(plugin, catalog) {
            push_prefetch_candidate(
                &mut out,
                &mut seen_digests,
                &mut total_bytes,
                plugin_id,
                bundle,
            );
        }
    }
    // Tier 0b: same-plugin associated bundles (detail/sub-pages) and navigation_targets bundles.
    let mut associated_plugins: BTreeSet<&str> = BTreeSet::new();
    for plugin in &entry_plugins {
        associated_plugins.insert(plugin.plugin_id.as_str());
        for target in &plugin.navigation_targets {
            associated_plugins.insert(target.as_str());
        }
    }
    for plugin in &catalog.plugins {
        if !associated_plugins.contains(plugin.plugin_id.as_str()) {
            continue;
        }
        for bundle in &plugin.extensions.web_bundles {
            push_prefetch_candidate(
                &mut out,
                &mut seen_digests,
                &mut total_bytes,
                &plugin.plugin_id,
                bundle,
            );
        }
    }
    out
}

#[cfg(test)]
#[path = "../../../../tests/unit/extension/capability/bundle/events/tests.rs"]
mod tests;
