//! Entry models and filters for the account's local plugin UI projection.

use std::collections::BTreeSet;

use flare_im_plugin_sdk_protocol::{
    manifest::{
        ClientPlatform, UiContribution, UiContributionKind, is_ui_client_action, is_ui_icon_name,
    },
    ui::{
        ClientPlugin, UiActionTarget, UiAudience, UiCatalog, UiEntryAvailability, UiEntrySummary,
        UiUpgrade,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{bounded, invalid, valid_locale};
use crate::error::Result;

/// A "+" panel entry declared by an authorized plugin (`composer-action`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginComposerAction {
    pub plugin_id: String,
    pub contribution_id: String,
    /// Contribution title in the requested locale (exact tag, then language).
    pub title: String,
    /// Kit icon name; absent when undeclared or malformed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub order: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_screen_rank: Option<u16>,
    /// Who sees the entry (conversation types and roles); absent means everyone.
    /// Hosts filter with the open conversation; presentation only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<UiAudience>,
    /// The host action the entry stands for, absent when
    /// undeclared or malformed. A host lists the entry only while it offers
    /// that action for the plugin, and runs it instead of the contribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_action: Option<String>,
    /// The plugin's declaration of whether the entry can be used now, asked
    /// by the SDK before listing it (see [`UiEntryAvailability`]); never on
    /// the wire, hosts only see entries that passed.
    #[serde(skip)]
    pub availability: Option<UiEntryAvailability>,
    /// Set when this client cannot show the entry: an upgrade placeholder
    /// (`minBuild` when the plugin names one). Hosts list it with a "needs
    /// update" mark and open the upgrade prompt instead of the form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<UiUpgrade>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ComposerActionsRequest {
    pub platform: ClientPlatform,
    #[serde(default)]
    pub locale: String,
}
pub(crate) fn parse_composer_actions(request: Value) -> Result<ComposerActionsRequest> {
    bounded(&request)?;
    let parsed: ComposerActionsRequest =
        crate::domain::content::policy::json::from_value(request).map_err(|_| invalid())?;
    if !valid_locale(&parsed.locale) {
        return Err(invalid());
    }
    Ok(parsed)
}
/// Composer actions of `catalog` for `platform`, by order then title. The
/// server already trimmed the catalog by grant, capability policy and user
/// consent, so this only drops what a client cannot render: another app's
/// catalog, other platforms, unknown schema versions and invalid
/// documents. An upgrade placeholder is listed with `upgrade` set; an unsupported one
/// (a native capability this host withholds) is not listed. An entry declaring an availability the catalog does not offer
/// (a malformed one, or an operation outside the plugin's offered operations)
/// is dropped too. The projection resolves availability in the background.
pub(crate) fn composer_actions(
    app: &str,
    catalog: &UiCatalog,
    platform: ClientPlatform,
    locale: &str,
) -> Vec<PluginComposerAction> {
    if catalog.app_id != app {
        return Vec::new();
    }
    let mut actions: Vec<_> = catalog
        .plugins
        .iter()
        .filter(|plugin| plugin.extensions.platforms.contains(&platform))
        .flat_map(|plugin| {
            plugin
                .extensions
                .contributions
                .iter()
                .filter(|c| listable_composer_action(plugin, c))
                .map(|c| PluginComposerAction {
                    plugin_id: plugin.plugin_id.clone(),
                    contribution_id: c.id.clone(),
                    title: c.schema.localized_title(locale).to_owned(),
                    icon: c.icon.clone().filter(|icon| is_ui_icon_name(icon)),
                    order: plugin
                        .configuration
                        .get("composerOrder")
                        .and_then(Value::as_i64)
                        .and_then(|order| i32::try_from(order).ok())
                        .map_or(c.order, |order| order.saturating_add(c.order)),
                    first_screen_rank: c.first_screen_rank,
                    audience: c.audience.clone().filter(|a| *a != UiAudience::default()),
                    client_action: c.client_action.clone().filter(|a| is_ui_client_action(a)),
                    availability: c.availability.clone(),
                    upgrade: c.upgrade.clone(),
                })
        })
        .collect();
    actions.sort_by(|a, b| {
        (a.order, &a.title, &a.contribution_id).cmp(&(b.order, &b.title, &b.contribution_id))
    });
    actions
}
/// A "Me" (account) screen entry declared by an authorized plugin
/// (`account-entry`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginAccountEntry {
    pub plugin_id: String,
    pub contribution_id: String,
    /// Contribution title in the requested locale (exact tag, then language).
    pub title: String,
    /// Kit icon name; absent when undeclared or malformed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub order: i32,
    /// The `page` contribution of the same plugin the entry opens; empty on
    /// an upgrade placeholder, which opens nothing.
    pub page: String,
    /// The subtitle source: a `query` operation (called with `{}`) and the
    /// pointer of a scalar in its result data. Never called while listing;
    /// the host calls it when it shows the entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<UiEntrySummary>,
    /// Set when this client cannot show the entry: an upgrade placeholder
    /// (`minBuild` when the plugin names one). Hosts list it with a "needs
    /// update" mark and open the upgrade prompt instead of a page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<UiUpgrade>,
}

/// One approved, exact scan route. This is generic plugin infrastructure;
/// payload parsing and business decisions remain with the plugin and the business SDK.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginScanHandler {
    pub plugin_id: String,
    pub provider_name: String,
    pub route_key: String,
    pub resolve: String,
    pub pages: Vec<String>,
    pub sources: Vec<flare_im_plugin_sdk_protocol::manifest::UiScanSource>,
}

pub(crate) fn scan_handlers(
    app: &str,
    catalog: &UiCatalog,
    platform: ClientPlatform,
    locale: &str,
) -> Vec<PluginScanHandler> {
    if catalog.app_id != app {
        return Vec::new();
    }
    let mut handlers: Vec<_> = catalog
        .plugins
        .iter()
        .filter(|plugin| plugin.extensions.platforms.contains(&platform))
        .flat_map(|plugin| {
            plugin.extensions.contributions.iter().filter_map(move |c| {
                if c.kind != UiContributionKind::ScanHandler
                    || c.schema_version != 1
                    || c.schema.validate().is_err()
                {
                    return None;
                }
                let scan = c.scan.as_ref()?;
                if scan.validate().is_err()
                    || !plugin.operations.contains(&scan.resolve)
                    || !plugin.query_operations.contains(&scan.resolve)
                    || !scan.pages.iter().all(|id| {
                        plugin.extensions.contributions.iter().any(|p| {
                            &p.id == id
                                && p.kind == UiContributionKind::Page
                                && p.schema_version == 1
                        })
                    })
                {
                    return None;
                }
                Some(PluginScanHandler {
                    plugin_id: plugin.plugin_id.clone(),
                    provider_name: c.schema.localized_title(locale).to_owned(),
                    route_key: scan.route_key.clone(),
                    resolve: scan.resolve.clone(),
                    pages: scan.pages.clone(),
                    sources: scan.sources.clone(),
                })
            })
        })
        .collect();
    // A conflicting catalog is closed instead of letting list order choose who
    // handles an already-issued link. Registry ownership normally prevents it.
    let mut seen = std::collections::BTreeMap::new();
    for handler in &handlers {
        *seen.entry(handler.route_key.clone()).or_insert(0) += 1;
    }
    handlers.retain(|handler| seen[&handler.route_key] == 1);
    handlers.sort_by(|a, b| a.route_key.cmp(&b.route_key));
    handlers
}
/// Account entries of `catalog` for `platform`, by order then title, with the
/// same rules as [`composer_actions`]: the server already trimmed the catalog,
/// so this only drops what a client cannot render (another app's
/// catalog, other platforms, unknown schema versions, invalid
/// documents, an entry whose page is not in the catalog, a summary operation
/// the catalog does not offer). An upgrade placeholder is listed with
/// `upgrade` set and no page.
pub(crate) fn account_entries(
    app: &str,
    catalog: &UiCatalog,
    platform: ClientPlatform,
    locale: &str,
) -> Vec<PluginAccountEntry> {
    if catalog.app_id != app {
        return Vec::new();
    }
    let mut entries: Vec<_> = catalog
        .plugins
        .iter()
        .filter(|plugin| plugin.extensions.platforms.contains(&platform))
        .flat_map(|plugin| {
            plugin
                .extensions
                .contributions
                .iter()
                .filter(|c| {
                    c.kind == UiContributionKind::AccountEntry
                        // No build of this client offers it: not listed at all.
                        && !c.upgrade.as_ref().is_some_and(|u| u.unsupported)
                        && c.schema_version == 1
                        && c.schema.validate().is_ok()
                })
                .filter_map(move |c| {
                    if c.upgrade.is_some() {
                        return Some(PluginAccountEntry {
                            plugin_id: plugin.plugin_id.clone(),
                            contribution_id: c.id.clone(),
                            title: c.schema.localized_title(locale).to_owned(),
                            icon: c.icon.clone().filter(|icon| is_ui_icon_name(icon)),
                            order: c.order,
                            page: String::new(),
                            summary: None,
                            upgrade: c.upgrade.clone(),
                        });
                    }
                    let page = match c.schema.actions.as_slice() {
                        [action] => match &action.target {
                            UiActionTarget::Page { page, .. } => page,
                            _ => return None,
                        },
                        _ => return None,
                    };
                    if !plugin
                        .extensions
                        .contributions
                        .iter()
                        .any(|p| &p.id == page && p.kind == UiContributionKind::Page)
                    {
                        return None;
                    }
                    Some(PluginAccountEntry {
                        plugin_id: plugin.plugin_id.clone(),
                        contribution_id: c.id.clone(),
                        title: c.schema.localized_title(locale).to_owned(),
                        icon: c.icon.clone().filter(|icon| is_ui_icon_name(icon)),
                        order: c.order,
                        page: page.clone(),
                        summary: c.summary.clone().filter(|summary| {
                            summary.validate().is_ok()
                                && plugin.operations.contains(&summary.operation)
                        }),
                        upgrade: None,
                    })
                })
        })
        .collect();
    entries.sort_by(|a, b| {
        (a.order, &a.title, &a.contribution_id).cmp(&(b.order, &b.title, &b.contribution_id))
    });
    entries
}

fn listable_composer_action(plugin: &ClientPlugin, contribution: &UiContribution) -> bool {
    contribution.kind == UiContributionKind::ComposerAction
        && !contribution
            .upgrade
            .as_ref()
            .is_some_and(|upgrade| upgrade.unsupported)
        && contribution.schema_version == 1
        && contribution.schema.validate().is_ok()
        && contribution
            .audience
            .as_ref()
            .is_none_or(|audience| audience.validate().is_ok())
        && contribution
            .availability
            .as_ref()
            .is_none_or(|availability| {
                availability.validate().is_ok()
                    && plugin.operations.contains(&availability.operation)
            })
}

/// All listable contributions using this question, across client platforms.
pub(crate) fn admitted_composer_paths(
    catalog: &UiCatalog,
    plugin_id: &str,
    operation: &str,
    data: &Value,
) -> BTreeSet<String> {
    catalog
        .plugins
        .iter()
        .filter(|plugin| plugin.plugin_id == plugin_id && !plugin.extensions.platforms.is_empty())
        .flat_map(|plugin| {
            plugin
                .extensions
                .contributions
                .iter()
                .filter(|c| listable_composer_action(plugin, c))
        })
        .filter_map(|contribution| contribution.availability.as_ref())
        .filter(|availability| availability.operation == operation && availability.admits(data))
        .map(|availability| availability.path.clone())
        .collect()
}
