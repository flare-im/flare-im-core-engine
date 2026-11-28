use super::*;

impl CapabilityApi {
    /// Composer ("+" panel) entries of the plugins the current user may use on
    /// `platform`, titles in `locale`, sorted by order then title. Reads a fresh
    /// catalog each call; no further grant check, the server already trimmed it.
    /// An entry declaring `availability` is listed only when its plugin says
    /// it can be used now (see `capability_entry_availability.rs`).
    pub async fn composer_actions(
        &self,
        platform: flare_im_plugin_protocol::manifest::ClientPlatform,
        locale: &str,
    ) -> Result<Vec<crate::extension::capability::ui::PluginComposerAction>> {
        self.session_guard
            .run(async {
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                let actions = crate::extension::capability::ui::composer_actions(
                    &self.default_tenant_id,
                    &catalog,
                    platform,
                    locale,
                );
                self.admitted_composer_actions(actions).await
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
    /// sorted by order then title. Reads a fresh catalog each call; no further
    /// grant check, the server already trimmed it. A `summary` is never called
    /// here: the host dispatches its `query` operation (input `{}`) when it
    /// shows the entry and reads the scalar at `summary.path`.
    pub async fn account_entries(
        &self,
        platform: flare_im_plugin_protocol::manifest::ClientPlatform,
        locale: &str,
    ) -> Result<Vec<crate::extension::capability::ui::PluginAccountEntry>> {
        self.session_guard
            .run(async {
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                Ok(crate::extension::capability::ui::account_entries(
                    &self.default_tenant_id,
                    &catalog,
                    platform,
                    locale,
                ))
            })
            .await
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
            .await?;
        Ok(serde_json::json!({ "entries": entries }))
    }

    pub async fn scan_handlers(
        &self,
        platform: flare_im_plugin_protocol::manifest::ClientPlatform,
        locale: &str,
    ) -> Result<Vec<crate::extension::capability::ui::PluginScanHandler>> {
        self.session_guard
            .run(async {
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                Ok(crate::extension::capability::ui::scan_handlers(
                    &self.default_tenant_id,
                    &catalog,
                    platform,
                    locale,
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
    /// Refresh on login, tenant change and plugin state change. The returned
    /// catalog expires; callers must drop it on logout and never persist secrets.
    /// Each plugin carries `configuration`: the client-visible subset of its
    /// tenant configuration (keys marked `x-flare-client-visible`), absent when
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
    /// A fresh catalog read; presentations waiting meanwhile share it
    /// ([`crate::runtime::extension::host::CatalogFlight`]). The request carries the descriptor of the host's
    /// profile (`{"descriptor": ...}`, [`Self::plugin_client`]) and the catalog
    /// is read plugin by plugin with the same vocabulary
    /// ([`crate::extension::capability::ui::parse_catalog`]): a contribution
    /// this client cannot read becomes an upgrade placeholder, a plugin it
    /// cannot read costs only that plugin. A catalog that cannot be read at all
    /// is `sdk.plugin.catalog_unreachable`.
    pub(super) async fn fetch_plugin_ui_catalog(
        &self,
    ) -> Result<(Value, flare_im_plugin_protocol::ui::UiCatalog)> {
        use crate::extension::capability::plugin_errors::PLUGIN_CATALOG_UNREACHABLE_KEY;
        let unreachable = || {
            CoreSdkError::localized(
                ErrorCode::ServiceUnavailable,
                PLUGIN_CATALOG_UNREACHABLE_KEY,
            )
        };
        let generation = self.catalog_flight.generation();
        let user = self.session_guard.capture_user().await?.unwrap_or_default();
        // What this client renders: Core selects every contribution's variant
        // by it, and this read takes out what still does not fit.
        let client = self.plugin_client();
        let result = self
            .dispatch(
                flare_im_plugin_protocol::ui::UI_CATALOG_OPERATION,
                serde_json::json!({ "descriptor": client.descriptor }),
                None,
                None,
                None,
            )
            .await
            .map_err(|error| match error.code() {
                Some(ErrorCode::NotConnected) => error,
                _ => {
                    tracing::debug!(target: "flare_sdk.plugin", %error, "plugin catalog read failed");
                    unreachable()
                }
            })?;
        if !result.success {
            return Err(unreachable());
        }
        let mut catalog =
            crate::extension::capability::ui::parse_catalog(&result.data, &client.vocabulary)
                .ok_or_else(unreachable)?;
        // Evaluated against the device clock from here on: move the server's deadline onto it.
        crate::extension::capability::ui::localize_validity(&mut catalog, &self.server_clock);
        if catalog.plugins.len() > 128 {
            return Err(CoreSdkError::system("plugin UI catalog limit"));
        }
        self.catalog_flight
            .completed(user, generation, catalog.clone());
        // Open web bundle pages the catalog no longer serves close here.
        self.reconcile_bundle_sessions(&catalog);
        Ok((result.data, catalog))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn list_capabilities(&self) -> Result<Vec<CapabilityDescriptorDto>> {
        let epoch = self.http_request_context.core_epoch().await;
        let api = self.clone();
        self.session_guard
            .run(async move {
                let ch = api.connect().await?;
                let mut client = CapabilityServiceClient::new(ch);
                let mut req =
                    tonic::Request::new(flare_grpc_proto::capability::ListCapabilitiesRequest {});
                api.enrich_metadata(&mut req, epoch).await?;
                let resp = client.list_capabilities(req).await.map_err(|s| {
                    CoreSdkError::system(format!("ListCapabilities: {}", s.message()))
                })?;
                api.http_request_context.ensure_core_epoch(epoch).await?;
                let out = resp
                    .into_inner()
                    .capabilities
                    .into_iter()
                    .map(|c| CapabilityDescriptorDto {
                        capability_id: c.capability_id,
                        plugin_id: c.plugin_id,
                        version: c.version,
                        scope: c.scope,
                        visibility: c.visibility,
                        permissions: c.permissions,
                        message_types: c.message_types,
                        timeout_ms: c.timeout_ms,
                        description: c.description,
                    })
                    .collect();
                Ok(out)
            })
            .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn list_capabilities(&self) -> Result<Vec<CapabilityDescriptorDto>> {
        Err(CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            "sdk.capability.wasm_not_supported",
        ))
    }
}
