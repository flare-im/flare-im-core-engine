use super::*;
use crate::extension::capability::ui;
use flare_im_plugin_sdk_protocol::ui::{
    ClientUiDescriptor, UiCatalog, UiCatalogRequest, UiCatalogUnchanged,
};

pub(super) struct CatalogBody {
    user: String,
    descriptor: ClientUiDescriptor,
    digest: String,
    raw: Value,
    catalog: UiCatalog,
}

impl CapabilityApi {
    /// Composer ("+" panel) entries of the plugins the current user may use on
    /// `platform`, titles in `locale`, sorted by order then title. Reads the
    /// account's local catalog and uses the last known availability answers.
    /// Missing or stale data is checked in the background.
    pub async fn composer_actions(
        &self,
        platform: flare_im_plugin_sdk_protocol::manifest::ClientPlatform,
        locale: &str,
    ) -> Result<Vec<crate::extension::capability::ui::PluginComposerAction>> {
        self.session_guard
            .run_with_user(|user| async move {
                let user = user.unwrap_or_default();
                let Some(projection) = self.listing_catalog(&user) else {
                    return Ok(Vec::new());
                };
                let actions = ui::composer_actions(
                    &self.default_app_id,
                    &projection.catalog,
                    platform,
                    locale,
                );
                Ok(self.admitted_composer_actions(&user, projection, actions))
            })
            .await
    }
    /// Binding form of [`Self::composer_actions`]: `{platform, locale}` in,
    /// `{actions: [{pluginId, contributionId, title, icon?, order, audience?, clientAction?}]}`
    /// out. `audience` (`{conversationTypes?, conversationRoles?}`, the roles
    /// opaque ids the business layer gives its members) is for the host to
    /// filter by the open conversation and the viewer's roles in it;
    /// `clientAction` is the host action the entry stands for.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_composer_actions(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_composer_actions_now(request))
    }
    pub(super) async fn plugin_composer_actions_now(&self, request: Value) -> Result<Value> {
        let request = crate::extension::capability::ui::parse_composer_actions(request)?;
        let actions = self
            .composer_actions(request.platform, &request.locale)
            .await?;
        Ok(serde_json::json!({ "actions": actions }))
    }
    /// "Me" (account) screen entries of the plugins the current user may use
    /// on `platform` (`account-entry` contributions), titles in `locale`,
    /// sorted by order then title, from the account's local catalog.
    /// `None` while the account has no local catalog yet (a background read
    /// is started, and `CatalogChanged` follows when it lands).
    /// The host dispatches a summary's `query` operation (input `{}`) when it
    /// shows the entry and reads the scalar at `summary.path`.
    pub async fn account_entries(
        &self,
        platform: flare_im_plugin_sdk_protocol::manifest::ClientPlatform,
        locale: &str,
    ) -> Result<Option<Vec<crate::extension::capability::ui::PluginAccountEntry>>> {
        self.session_guard
            .run_with_user(|user| async move {
                Ok(self
                    .listing_catalog(&user.unwrap_or_default())
                    .map(|projection| {
                        ui::account_entries(
                            &self.default_app_id,
                            &projection.catalog,
                            platform,
                            locale,
                        )
                    }))
            })
            .await
    }
    /// Authorize a pending action against a fresh catalog, using the same
    /// selection as the local list. Include the catalog so callers can
    /// distinguish revoked grants from entries unsupported on this platform.
    pub async fn refresh_account_entries(
        &self,
        platform: flare_im_plugin_sdk_protocol::manifest::ClientPlatform,
    ) -> Result<(Vec<ui::PluginAccountEntry>, UiCatalog)> {
        let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
        let entries = ui::account_entries(&self.default_app_id, &catalog, platform, "");
        Ok((entries, catalog))
    }

    /// Binding form of [`Self::account_entries`]: `{platform, locale}` in,
    /// `{entries: [{pluginId, contributionId, title, icon?, order, page,
    /// summary?: {operation, path}}]}` out. `page` is the plugin's page
    /// contribution the entry opens.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_account_entries(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_account_entries_now(request))
    }
    pub(super) async fn plugin_account_entries_now(&self, request: Value) -> Result<Value> {
        let request = crate::extension::capability::ui::parse_composer_actions(request)?;
        let entries = self
            .account_entries(request.platform, &request.locale)
            .await?
            .unwrap_or_default();
        Ok(serde_json::json!({ "entries": entries }))
    }

    /// Approved scan routes from the account's local catalog.
    pub async fn scan_handlers(
        &self,
        platform: flare_im_plugin_sdk_protocol::manifest::ClientPlatform,
        locale: &str,
    ) -> Result<Vec<crate::extension::capability::ui::PluginScanHandler>> {
        self.session_guard
            .run_with_user(|user| async move {
                Ok(self.listing_catalog(&user.unwrap_or_default()).map_or_else(
                    Vec::new,
                    |projection| {
                        ui::scan_handlers(
                            &self.default_app_id,
                            &projection.catalog,
                            platform,
                            locale,
                        )
                    },
                ))
            })
            .await
    }

    /// Binding form: `{platform, locale}` to `{handlers: [...]}`.
    pub async fn plugin_scan_handlers(&self, request: Value) -> Result<Value> {
        let request = crate::extension::capability::ui::parse_composer_actions(request)?;
        let handlers = self
            .scan_handlers(request.platform, &request.locale)
            .await?;
        Ok(serde_json::json!({ "handlers": handlers }))
    }
    /// Refresh on login, app change and plugin state change. The returned
    /// catalog expires; callers must drop it on logout and never persist secrets.
    /// Each plugin carries `configuration`: the client-visible subset of its
    /// app configuration (keys marked `x-flare-client-visible`), absent when
    /// empty.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_ui_catalog(&self) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_ui_catalog_now())
    }
    pub(super) async fn plugin_ui_catalog_now(&self) -> Result<Value> {
        Ok(self.fetch_plugin_ui_catalog().await?.0)
    }
    /// A fresh catalog read; presentations waiting meanwhile share it.
    /// The request carries the descriptor of the host's
    /// profile and the last digest for that account and profile. The catalog
    /// is read plugin by plugin with the same vocabulary
    /// ([`crate::extension::capability::ui::parse_catalog`]): a contribution
    /// this client cannot read becomes an upgrade placeholder, a plugin it
    /// cannot read costs only that plugin. An unreadable catalog reports
    /// `sdk.plugin.catalog_unreachable`; a lapsed projection keeps its specific error.
    pub(super) async fn fetch_plugin_ui_catalog(
        &self,
    ) -> Result<(Value, flare_im_plugin_sdk_protocol::ui::UiCatalog)> {
        let generation = self.catalog_flight.generation();
        let user = self.session_guard.capture_user().await?.unwrap_or_default();
        let (raw, catalog) = self.request_plugin_ui_catalog(&user).await?;
        self.catalog_flight
            .completed(user, generation, catalog.clone());
        // Open web bundle pages the fresh catalog no longer serves close here.
        self.reconcile_bundle_sessions(&catalog);
        Ok((raw, catalog))
    }

    pub(super) async fn request_plugin_ui_catalog(
        &self,
        user: &str,
    ) -> Result<(Value, flare_im_plugin_sdk_protocol::ui::UiCatalog)> {
        use crate::extension::capability::plugin_errors::{
            PLUGIN_CATALOG_UNREACHABLE_KEY, PLUGIN_PROJECTION_LAPSED_KEY,
        };
        let unreachable = || {
            CoreSdkError::localized(
                ErrorCode::ServiceUnavailable,
                PLUGIN_CATALOG_UNREACHABLE_KEY,
            )
        };
        // What this client renders: Core selects every contribution's variant
        // by it, and this read takes out what still does not fit.
        let client = self.plugin_client();
        let mut body = self.catalog_body.lock().await;
        let cached = body
            .as_ref()
            .filter(|entry| entry.user == user && entry.descriptor == client.descriptor);
        let request = UiCatalogRequest {
            descriptor: client.descriptor,
            digest: cached.map(|entry| entry.digest.clone()),
        };
        let dispatch = || async {
            self.dispatch(
                flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION,
                serde_json::json!(&request), None, None, Some(user),
            ).await.map_err(|error| match &error {
                _ if error.code() == Some(ErrorCode::NotConnected) => error,
                CoreSdkError::Localized { reason, .. } if reason == PLUGIN_PROJECTION_LAPSED_KEY => error,
                _ => {
                    tracing::debug!(target: "flare_sdk.plugin", %error, "plugin catalog read failed");
                    unreachable()
                }
            })
        };
        let mut result = dispatch().await?;
        if result.success && cached.is_none() && result.data["unchanged"] == true {
            result = dispatch().await?;
        }
        self.session_guard.ensure_unchanged(Some(user)).await?;
        if !result.success {
            return Err(unreachable());
        }
        let (digest, raw, mut catalog) =
            read_catalog_body(result.data, cached, &client.vocabulary).ok_or_else(unreachable)?;
        if catalog.app_id != self.default_app_id || catalog.plugins.len() > 128 {
            return Err(unreachable());
        }
        *body = Some(CatalogBody {
            user: user.to_owned(),
            descriptor: request.descriptor,
            digest,
            raw: raw.clone(),
            catalog: catalog.clone(),
        });
        // Evaluated against the device clock from here on: move the server's deadline onto it.
        crate::extension::capability::ui::localize_validity(&mut catalog, &self.server_clock);
        Ok((raw, catalog))
    }

    pub async fn list_capabilities(&self) -> Result<Vec<CapabilityDescriptorDto>> {
        let http = self.http.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ServiceUnavailable,
                "sdk.plugin.catalog_unreachable",
            )
        })?;
        self.session_guard
            .run(async {
                type Directory =
                    crate::infrastructure::protocol::wire::capability::HttpCapabilityDirectory;
                let response: HttpApiResponse<Directory> =
                    http.get("/api/v1/capabilities", None).await?;
                let directory = unwrap_api_response(response, "list capabilities")?;
                Ok(directory.capabilities.into_iter().map(Into::into).collect())
            })
            .await
    }
}

fn read_catalog_body(
    mut data: Value,
    cached: Option<&CatalogBody>,
    vocabulary: &flare_im_plugin_sdk_protocol::ui::UiVocabulary,
) -> Option<(String, Value, UiCatalog)> {
    if data.get("unchanged").is_some() {
        let lease: UiCatalogUnchanged = serde_json::from_value(data).ok()?;
        let cached = cached?;
        let mut raw = cached.raw.clone();
        raw["version"] = Value::from(lease.version);
        raw["validUntilMs"] = Value::from(lease.valid_until_ms);
        let mut catalog = cached.catalog.clone();
        catalog.version = lease.version;
        catalog.valid_until_ms = lease.valid_until_ms;
        return Some((cached.digest.clone(), raw, catalog));
    }
    let envelope = data.as_object_mut()?;
    let digest = envelope.remove("digest")?.as_str()?.to_owned();
    let raw = envelope.remove("catalog")?;
    if !envelope.is_empty() || !flare_im_plugin_sdk_protocol::manifest::is_sha256_digest(&digest) {
        return None;
    }
    let catalog = ui::parse_catalog(&raw, vocabulary)?;
    Some((digest, raw, catalog))
}
