//! What reaches an open bundle besides answers: the events it subscribed to
//! (`theme.changed`, `locale.changed`, `visibility.changed`,
//! `catalog.changed`, `entity.state`) and `lifecycle.revoked` when the catalog
//! stops serving what it opened. Also what a successful catalog read means
//! for the cache: which digests are still named, and which entry bundles are
//! worth fetching ahead on Wi-Fi.
use std::collections::BTreeSet;

use flare_im_plugin_sdk_protocol::bridge::{
    BridgeEnvelope, BridgeEvent, BridgeTheme, EntityStatePayload, LocaleChangedPayload,
    RevokeReason, VisibilityChangedPayload,
};
use flare_im_plugin_sdk_protocol::bundle::WebBundleDecl;
use flare_im_plugin_sdk_protocol::manifest::UiContributionKind;
use flare_im_plugin_sdk_protocol::state::SharedState;
use flare_im_plugin_sdk_protocol::ui::{UiActionTarget, UiCatalog};
use serde_json::{Value, json};

use super::broker::SessionContext;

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

/// Why `catalog` no longer serves what `context` opened, or `None` when it
/// still does: the plugin left the catalog (disabled, uninstalled, suspended
/// for the viewer), the plugin moved to another version, the bundle was
/// withdrawn or replaced by other bytes, or the contribution stopped opening
/// it.
pub fn revocation(context: &SessionContext, catalog: &UiCatalog) -> Option<RevokeReason> {
    let Some(plugin) = catalog
        .plugins
        .iter()
        .find(|plugin| plugin.plugin_id == context.plugin_id)
    else {
        return Some(RevokeReason::Disabled);
    };
    if plugin.version != context.plugin_version {
        return Some(RevokeReason::Replaced);
    }
    let opened = plugin
        .extensions
        .contributions
        .iter()
        .find(|contribution| contribution.id == context.contribution_id)
        .and_then(|contribution| contribution.bundle.as_ref())
        .is_some_and(|bundle| bundle.id == context.bundle_id);
    match plugin.extensions.web_bundle(&context.bundle_id) {
        None => Some(RevokeReason::Withdrawn),
        Some(entry) if entry.sha256 != context.sha256 => Some(RevokeReason::Replaced),
        Some(_) if !opened => Some(RevokeReason::Withdrawn),
        Some(_) => None,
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

/// Bundles worth fetching ahead (design 8.3: on Wi-Fi, when idle): those an
/// entry opens, a "+" form itself or the page a "Me" entry or a "+" action
/// leads to, by plugin.
pub fn prefetch_candidates(catalog: &UiCatalog) -> Vec<(String, WebBundleDecl)> {
    let mut out = Vec::new();
    for plugin in &catalog.plugins {
        let contributions = &plugin.extensions.contributions;
        let entry_pages: BTreeSet<&str> = contributions
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    UiContributionKind::AccountEntry | UiContributionKind::ComposerAction
                )
            })
            .flat_map(|c| c.schema.actions.iter())
            .filter_map(|action| match &action.target {
                UiActionTarget::Page { page, plugin_id }
                    if plugin_id.as_deref().is_none_or(|id| id == plugin.plugin_id) =>
                {
                    Some(page.as_str())
                }
                _ => None,
            })
            .collect();
        let wanted: BTreeSet<&str> = contributions
            .iter()
            .filter(|c| {
                c.kind == UiContributionKind::ComposerAction
                    || (c.kind == UiContributionKind::Page && entry_pages.contains(c.id.as_str()))
            })
            .filter_map(|c| c.bundle.as_ref().map(|bundle| bundle.id.as_str()))
            .collect();
        for bundle in &plugin.extensions.web_bundles {
            if wanted.contains(bundle.id.as_str()) {
                out.push((plugin.plugin_id.clone(), bundle.clone()));
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "../../../../tests/unit/extension/capability/bundle/events/tests.rs"]
mod tests;
