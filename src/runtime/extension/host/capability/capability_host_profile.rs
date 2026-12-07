//! `plugin.set_host_profile` for hosts; the profile itself is
//! [`crate::runtime::extension::host::PluginHostProfile`].
use serde_json::Value;

use super::catalog_projection::RefreshCatalog;

use crate::error::Result;
use crate::runtime::extension::host::{AppIdentity, parse_profile};
use crate::runtime::session::ClientRuntime;

impl ClientRuntime {
    /// `plugin.set_host_profile`: `{platform, kitVocabulary, nativeAllowlist?,
    /// bundleRuntime?}`. Declares what the host renders plugin views with:
    /// the kit's `PLUGIN_UI_VOCABULARY`, the native capabilities the app
    /// allows and its web bundle runtime. Call it after `init`, before or
    /// after login; it lasts until the next call. A different profile drops
    /// the catalog read in flight, refreshes the local catalog, and announces the cards presented lately
    /// again, so hosts present them against what the new profile selects.
    /// Until a host calls it, plugin views are read with vocabulary version 1
    /// and no native capability.
    pub async fn set_plugin_host_profile(&self, request: Value) -> Result<()> {
        let (slot, identity, capability) = {
            let inner = self.read_inner_async().await?;
            let config = inner.configured_config.clone().unwrap_or_default();
            (
                inner.plugin_host.clone(),
                AppIdentity {
                    build: config.app.build,
                    distribution: config.effective_distribution(),
                },
                inner.apis.as_ref().map(|apis| apis.capability_api.clone()),
            )
        };
        let profile = parse_profile(request, &identity)?;
        if slot.set(profile)
            && let Some(capability) = capability
        {
            capability.invalidate_plugin_catalog().await?;
            capability
                .refresh_invalidated_catalog(RefreshCatalog::Forced)
                .await;
        }
        Ok(())
    }
}
