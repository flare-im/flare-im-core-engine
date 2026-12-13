use super::*;

impl CapabilityApi {
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn resolve_plugin_message(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.resolve_plugin_message_now(request))
    }
    pub(super) async fn resolve_plugin_message_now(&self, request: Value) -> Result<Value> {
        self.session_guard
            .run(async {
                crate::extension::capability::ui::resolve(
                    &self.default_app_id,
                    request,
                    &self.server_clock,
                    &self.plugin_client().vocabulary,
                )
            })
            .await
    }
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_ui_action(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_ui_action_now(request))
    }
    pub(super) async fn plugin_ui_action_now(&self, request: Value) -> Result<Value> {
        self.session_guard
            .run(async {
                let client = self.plugin_client();
                crate::extension::capability::ui::action(
                    &self.default_app_id,
                    request,
                    &self.server_clock,
                    &client.vocabulary,
                    &client.native,
                )
            })
            .await
    }
    /// Native/Web hosts render the same Rust-evaluated presentation. No positive
    /// grant cache is kept between calls, and logout fences pending work.
    ///
    /// With `messageId`, the card is resolved over the state layers stored on
    /// that message, `payload ← shared ← local`: the shared layer is the entity
    /// state Core published (events and history), the local layer the viewer's
    /// own `data.messageState`. `hiddenWhen`, fields and blocks see the merged
    /// data. The result is the v2 view (`blocks`, `inputs`, `detail` when the
    /// document declares them) plus `data` (the merged data, only when
    /// `available`), `stateVersion` (local layer, 0 when none) and
    /// `sharedStateVersion` (shared layer, 0 when none).
    ///
    /// A card of an entity (`entityPath`) whose stored message has no shared
    /// layer, such as one cached before the client knew shared state, is read
    /// back from the server once in the background; a layer found there is
    /// stored and announced with `PluginStateChanged`, so the host presents
    /// the card again.
    ///
    /// A card whose contribution declares `viewerState` has its viewer layer
    /// read in the background while it is presented (missing, or computed from
    /// an older shared version than the one stored; again on a newer shared
    /// version when `refreshOn` has `sharedVersion`), throttled per card; the
    /// layer is stored and announced the same way.
    ///
    /// The view says why it is inert in `unavailableReason`; a catalog that
    /// cannot be read gives the inert summary with `catalog_unreachable`
    /// instead of an error, and a card Core marked as an unbound copy is
    /// read-only (`unbound_copy`). Concurrent presentations share one catalog
    /// read; none is kept after it.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn present_plugin_message(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.present_plugin_message_now(request))
    }
    pub(super) async fn present_plugin_message_now(&self, request: Value) -> Result<Value> {
        use crate::extension::capability::ui;
        let request = ui::parse_present(request)?;
        self.session_guard
            .run_with_user(|viewer| async move {
                let stored = match request.message_id.as_deref() {
                    Some(message_id) => {
                        self.stored_plugin_message(message_id, &request.message)
                            .await
                    }
                    None => None,
                };
                let viewer = viewer.unwrap_or_default();
                let catalog = match self.presentation_catalog().await {
                    Ok(catalog) => catalog,
                    Err(error) if error.code() == Some(ErrorCode::NotConnected) => {
                        return Err(error);
                    }
                    Err(error) => {
                        tracing::debug!(target: "flare_sdk.plugin", %error, "plugin catalog unavailable; card shown inert");
                        if let (Some(driver), Some(stored)) = (&self.viewer_state, &stored) {
                            driver.on_present(stored, None, &viewer, false);
                        }
                        let state = ui::CardState::of(stored.as_ref(), None);
                        return card_view(
                            flare_im_plugin_sdk_protocol::ui::ResolvedPluginView::unavailable(
                                &request.message,
                                flare_im_plugin_sdk_protocol::ui::UiUnavailableReason::CatalogUnreachable,
                            ),
                            &state,
                        );
                    }
                };
                let kind = request
                    .kind
                    .unwrap_or(flare_im_plugin_sdk_protocol::manifest::UiContributionKind::MessageContent);
                let contribution = ui::contribution_of(&catalog, &request.message, Some(kind));
                let entity =
                    contribution.and_then(|contribution| contribution.entity_of(&request.message.payload));
                let state = ui::CardState::of(stored.as_ref(), entity.as_deref());
                if let (Some(refetch), Some(stored), Some(entity)) =
                    (&self.plugin_state_refetch, &stored, entity.as_deref())
                {
                    refetch.on_present(stored, entity, &viewer);
                }
                let mut view = ui::present_card(
                    &catalog,
                    &request.message,
                    &state,
                    &ui::CardPresentation {
                        app: &self.default_app_id,
                        platform: request.platform,
                        kind,
                        locale: &request.locale,
                        viewer: &viewer,
                    },
                )?;
                if let (Some(previews), Some(stored)) = (&self.card_previews, &stored) {
                    previews.on_present(stored);
                }
                if let (Some(driver), Some(stored)) = (&self.viewer_state, &stored) {
                    // Every presented card is remembered (to present again when the
                    // catalog changes); only an interactive one reads its viewer layer.
                    let interactive =
                        !state.unbound && view.get("available") == Some(&Value::Bool(true));
                    driver.on_present(stored, contribution, &viewer, interactive);
                }
                // A "+" form or a card's "view all" with a web bundle offered to this
                // client says so, so the host opens the bundle only then.
                if self.bundle_offered(
                    &catalog,
                    &request.message.plugin_id,
                    &request.message.contribution_id,
                ) && let Some(object) = view.as_object_mut()
                {
                    object.insert("bundle".into(), Value::Bool(true));
                }
                card_view_value(view, &state)
            })
            .await
    }
    /// The server id of the message a card call comes from, for Core to check
    /// that it is the message bound to the card's entity: the stored message's
    /// server id, else the id the host gave.
    pub(super) fn card_message_id(
        requested: Option<&str>,
        stored: Option<&crate::domain::IMMessage>,
    ) -> Option<String> {
        stored
            .map(|stored| stored.server_id.trim())
            .filter(|id| !id.is_empty())
            .or(requested)
            .map(str::to_owned)
    }
    /// The catalog to present with: a read that completed while this
    /// presentation waited for it (a screen of cards shares one read), else
    /// one fresh authorization read while they are waiting.
    pub(super) async fn presentation_catalog(
        &self,
    ) -> Result<flare_im_plugin_sdk_protocol::ui::UiCatalog> {
        let user = self.session_guard.capture_user().await?.unwrap_or_default();
        let started = self.catalog_flight.reads();
        let _flight = self.catalog_flight.lock.lock().await;
        if let Some(catalog) = self.catalog_flight.shared_since(&user, started) {
            return Ok(catalog);
        }
        Ok(self.fetch_plugin_ui_catalog().await?.1)
    }
    /// Keep any catalog read in flight from being shared with later
    /// presentations.
    pub(crate) fn invalidate_catalog_reads(&self) {
        let _projection = self.projection();
        self.catalog_flight.invalidate();
    }
    /// The plugin catalog changed (the app returned to the foreground, say):
    /// a catalog read in flight is not shared any more, and the cards
    /// presented in the last minutes are announced with `PluginStateChanged`,
    /// so hosts present them again against a fresh catalog (a disabled
    /// plugin's cards turn inert, a re-enabled one's come back). The SDK does
    /// the same by itself when a plugin call answers disabled (the plugin or
    /// one of its features), not installed, no permission or unsupported
    /// platform.
    pub async fn invalidate_plugin_catalog(&self) -> Result<()> {
        self.invalidate_catalog_reads();
        self.plugin_host.bundles.choices.forget();
        if let Some(driver) = &self.viewer_state {
            driver.announce_recent(None).await;
        }
        Ok(())
    }
    /// After a failed plugin call: an answer that means the catalog is out of
    /// date invalidates in-flight reads and re-announces that plugin's recent
    /// cards.
    pub(super) async fn after_plugin_error(&self, error: &CoreSdkError, plugin_id: &str) {
        if crate::extension::capability::plugin_errors::invalidates_catalog(error) {
            self.invalidate_catalog_reads();
            if let Some(driver) = &self.viewer_state {
                driver.announce_recent(Some(plugin_id)).await;
            }
        }
    }
    /// A card call (action, detail, viewer layer) dispatched with the message
    /// it comes from (`messageId`, the card message's server id).
    pub(crate) async fn dispatch_card(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        message_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.dispatch_with(
            capability_id,
            payload,
            conversation_id,
            Some(&self.default_app_id),
            None,
            message_id,
        )
        .await
    }
    /// The stored message for `message_id` (server id or client message id), only
    /// when it carries the same plugin card. Read failures degrade to no state.
    pub(super) async fn stored_plugin_message(
        &self,
        message_id: &str,
        message: &flare_im_plugin_sdk_protocol::ui::PluginMessage,
    ) -> Option<crate::domain::IMMessage> {
        let store = self.messages.as_ref()?;
        let stored = match store.get(message_id).await {
            Ok(Some(stored)) => Some(stored),
            Ok(None) => store.get_by_client_msg_id(message_id).await.unwrap_or_else(|error| {
                tracing::warn!(target = "flare_sdk.plugin", %error, "read plugin message failed");
                None
            }),
            Err(error) => {
                tracing::warn!(target = "flare_sdk.plugin", %error, "read plugin message failed");
                None
            }
        }?;
        stored
            .plugin_message()
            .is_some_and(|envelope| {
                envelope.plugin_id == message.plugin_id
                    && envelope.contribution_id == message.contribution_id
            })
            .then_some(stored)
    }
    /// Best effort, after a successful action from a message card:
    /// - `data.sharedState` of the card's own entity is applied at once as the
    ///   shared layer (newer versions only), so the caller does not wait for
    ///   Core's broadcast; that broadcast of the same version is then a duplicate.
    /// - `data.messageState` is validated and stored as the local layer by version.
    ///
    /// One `PluginStateChanged` announces whatever changed (its version is the
    /// local layer's when that changed, the shared layer's otherwise). Failures
    /// are logged only; they never change the action result.
    pub(super) async fn write_plugin_message_state(
        &self,
        message_id: &str,
        message: &flare_im_plugin_sdk_protocol::ui::PluginMessage,
        entity: Option<&str>,
        response: &CapabilityDispatchResult,
    ) {
        use crate::domain::OperationApplyResult;
        if !response.success {
            return;
        }
        let local = response.data.get("messageState").and_then(|raw| {
            match crate::domain::content::policy::json::from_value::<
                flare_im_plugin_sdk_protocol::ui::PluginMessageState,
            >(raw.clone())
            {
                Ok(state) if state.validate().is_ok() => Some(state),
                _ => {
                    tracing::warn!(
                        target = "flare_sdk.plugin",
                        plugin_id = %message.plugin_id,
                        "plugin returned an invalid message state"
                    );
                    None
                }
            }
        });
        let shared =
            match flare_im_plugin_sdk_protocol::state::SharedState::from_result(&response.data) {
                Ok(Some(state)) if entity == Some(state.entity.as_str()) => Some(state),
                Ok(None) => None,
                Ok(Some(_)) | Err(_) => {
                    tracing::warn!(
                        target = "flare_sdk.plugin",
                        plugin_id = %message.plugin_id,
                        "plugin returned a shared state that is invalid or not this card's entity"
                    );
                    None
                }
            };
        if local.is_none() && shared.is_none() {
            return;
        }
        let (Some(store), Some(stored)) = (
            self.messages.as_ref(),
            self.stored_plugin_message(message_id, message).await,
        ) else {
            tracing::debug!(
                target = "flare_sdk.plugin",
                "plugin message state skipped: no matching local message"
            );
            return;
        };
        let mut changed = None;
        // The newest shared version known for the card: the plugin's local layer is never
        // fresh beyond it (`PluginMessageState::capped_at`).
        let mut known_shared = stored.plugin_shared_state_version();
        if let Some(state) = &shared {
            match store.apply_plugin_shared_state(message_id, state).await {
                Ok(OperationApplyResult::Applied) => {
                    changed = Some(state.version);
                    known_shared = known_shared.max(state.version);
                }
                Ok(result) => tracing::debug!(
                    target = "flare_sdk.plugin",
                    ?result,
                    version = state.version,
                    "plugin shared state not applied"
                ),
                Err(error) => tracing::warn!(
                    target = "flare_sdk.plugin",
                    %error,
                    "write plugin shared state failed"
                ),
            }
        }
        if let Some(state) = local.map(|state| state.capped_at(known_shared)) {
            match store.apply_plugin_message_state(message_id, &state).await {
                Ok(OperationApplyResult::Applied) => changed = Some(state.version),
                Ok(result) => tracing::debug!(
                    target = "flare_sdk.plugin",
                    ?result,
                    version = state.version,
                    "plugin message state not applied"
                ),
                Err(error) => tracing::warn!(
                    target = "flare_sdk.plugin",
                    %error,
                    "write plugin message state failed"
                ),
            }
        }
        if let (Some(version), Some(bus)) = (changed, &self.bus) {
            let message_id = if stored.server_id.trim().is_empty() {
                stored.client_msg_id
            } else {
                stored.server_id
            };
            bus.publish(crate::events::SdkEvent::Message(
                crate::events::MessageEvent::PluginStateChanged {
                    conversation_id: stored.conversation_id,
                    message_id,
                    version,
                },
            ));
        }
    }
    /// Refresh authorization, bind declared action input, then dispatch through
    /// the normal capability policy. Native/page targets return an explicit
    /// host instruction; only the application's allowlisted bridge executes it.
    ///
    /// The input is bound over the merged card data. An action with a `form`
    /// takes `formValues`, validated first: problems come back as
    /// `{kind: "formErrors", errors: [{input, issue}]}` and nothing is sent. An
    /// action owned by a choices block takes `selection` (option indices).
    /// With `messageId`, a successful operation's `data.sharedState` (this
    /// card's entity) and `data.messageState` are stored on that message; calls
    /// not made from a message ignore them.
    ///
    /// A card call carries the card message's server id to Core
    /// (`messageId`), which accepts it only from the message bound to the
    /// card's entity. A card Core marked as an unbound copy is refused here
    /// with `sdk.plugin.card_unbound`. Failures come back as `sdk.plugin.*`
    /// keys (see [`crate::extension::capability::plugin_errors`]); one meaning
    /// the plugin is no longer available invalidates the catalog and
    /// re-announces the plugin's recent cards. A plugin refusal whose code the
    /// card or form words (its document's `errors`) comes back instead as a
    /// refused operation with those words as `message`, as a page's does. A
    /// create result's `data.posted` (the card Core posted) is returned as it is.
    ///
    /// A native target comes back as `{kind: "host", target, payload}` for
    /// `plugin_capability_invoke` too.
    ///
    /// A page action names `page: {pluginId, page}` instead of `message`
    /// (see [`Self::plugin_page`]): it binds over the page view's `data`, a
    /// row action takes `row: {key, input}` as the view gave it, and it never
    /// carries `messageId`.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn invoke_plugin_action(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.invoke_plugin_action_now(request))
    }
    pub(super) async fn invoke_plugin_action_now(&self, request: Value) -> Result<Value> {
        use crate::extension::capability::ui;
        use flare_im_plugin_sdk_protocol::ui::UiActionTarget;
        if crate::extension::capability::ui_page::is_page_action(&request) {
            return self.invoke_page_action(request).await;
        }
        let request = ui::parse_invoke(request)?;
        self.session_guard
            .run_with_user(|user_id| async move {
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                let stored = match request.message_id.as_deref() {
                    Some(message_id) => {
                        self.stored_plugin_message(message_id, &request.message)
                            .await
                    }
                    None => None,
                };
                if stored
                    .as_ref()
                    .is_some_and(crate::domain::IMMessage::plugin_card_unbound)
                {
                    return Err(CoreSdkError::localized(
                        ErrorCode::PermissionDenied,
                        "sdk.plugin.card_unbound",
                    ));
                }
                let card_message_id =
                    Self::card_message_id(request.message_id.as_deref(), stored.as_ref());
                match ui::prepare_action(
                    &self.default_app_id,
                    &catalog,
                    &request,
                    stored.as_ref(),
                    &self.plugin_client().native,
                )? {
                    ui::PreparedAction::FormErrors(errors) => {
                        Ok(serde_json::json!({"kind":"formErrors","errors":errors}))
                    }
                    ui::PreparedAction::Reauthenticate(payload) => {
                        self.run_declared_reauthentication(
                            &catalog,
                            super::sensitive::DeclaredReauthentication {
                                plugin_id: &request.message.plugin_id,
                                contribution_id: &request.message.contribution_id,
                                action_id: &request.action_id,
                                platform: request.platform,
                                locale: &request.locale,
                                viewer: user_id.as_deref(),
                                conversation: stored
                                    .as_ref()
                                    .map(|m| m.conversation_id.as_str())
                                    .filter(|id| !id.is_empty())
                                    .or(request.conversation_id.as_deref()),
                                message: card_message_id.as_deref(),
                            },
                            crate::runtime::extension::host::capability_host::HostReply(payload),
                        )
                        .await
                    }
                    ui::PreparedAction::Ready {
                        target: UiActionTarget::Operation { operation },
                        payload,
                        entity,
                    } => {
                        if !catalog.plugins.iter().any(|plugin| {
                            plugin.plugin_id == request.message.plugin_id
                                && plugin.user_http_route(&operation).is_some()
                                && !plugin.transient_operations.contains(&operation)
                                && !plugin.sealed_operations.contains_key(&operation)
                        }) {
                            return Err(CoreSdkError::localized(
                                ErrorCode::PermissionDenied,
                                "sdk.plugin.ui_action_unavailable",
                            ));
                        }
                        let response = match self
                            .dispatch_with(
                                &operation,
                                payload,
                                request.conversation_id.as_deref(),
                                Some(&self.default_app_id),
                                user_id.as_deref(),
                                card_message_id.as_deref(),
                            )
                            .await
                        {
                            Ok(response) => response,
                            Err(error) => {
                                self.after_plugin_error(&error, &request.message.plugin_id)
                                    .await;
                                worded_refusal(&catalog, &request, &operation, error)?
                            }
                        };
                        if let Some(message_id) = request.message_id.as_deref() {
                            self.write_plugin_message_state(
                                message_id,
                                &request.message,
                                entity.as_deref(),
                                &response,
                            )
                            .await;
                        }
                        let outcome = operation_outcome(&response);
                        Ok(worded(&catalog, &request.message, &request.locale, outcome))
                    }
                    ui::PreparedAction::Ready {
                        target, payload, ..
                    } => Ok(crate::extension::capability::ui_page::page_navigation(
                        serde_json::json!({"kind":"host","target":target,"payload":payload}),
                        stored
                            .as_ref()
                            .map(|message| message.conversation_id.as_str())
                            .filter(|id| !id.is_empty())
                            .or(request.conversation_id.as_deref()),
                    )),
                }
            })
            .await
    }
    /// "View all" of a message card: invokes the contribution's detail operation
    /// with its input bound over the merged card data (`messageId` adds the
    /// stored state layers), then resolves the detail document against the
    /// result `data`. Returns that v2 view (`available`, `title`, `fields`,
    /// `actions`, `blocks?`, `inputs?`, and `nextCursor` while a paged detail
    /// has more). A plugin failure is an error; a card without a detail, or one
    /// the catalog no longer offers, is `sdk.plugin.ui_action_unavailable`.
    ///
    /// Paging: the next page is requested with `cursor` (the view's
    /// `nextCursor`) and `previous` (that view, as returned); the operation
    /// gets the first page's input plus `cursor`, and the page comes back
    /// appended to `previous` (entries continue in order, everything else stays
    /// as on the first page, `nextCursor` is the new page's). Without
    /// `previous` only the page is returned. A `cursor` on a detail that does
    /// not page, or a malformed one, is an invalid request.
    ///
    /// Refresh: `refresh` with `previous` (the shown view) re-reads the detail
    /// from its first page and follows the cursors until the entries are at
    /// least as many as `previous` showed, there is no next page, or
    /// [`ui::MAX_DETAIL_REFRESH_PAGES`] pages were read, so a host that
    /// re-reads a sheet after a state change keeps the pages it had loaded.
    /// The merged view replaces `previous`; any page failing fails the call,
    /// and the host keeps showing `previous`.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_detail(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_detail_now(request))
    }
    pub(super) async fn plugin_detail_now(&self, request: Value) -> Result<Value> {
        use crate::extension::capability::ui;
        let mut request = ui::parse_detail(request)?;
        let previous = request
            .previous
            .take()
            .map(|previous| {
                flare_im_plugin_sdk_protocol::ui::ShownPluginView::from_value(previous)
                    .ok_or_else(ui::invalid)
            })
            .transpose()?;
        self.session_guard
            .run_with_user(|user_id| async move {
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                let stored = match request.message_id.as_deref() {
                    Some(message_id) => {
                        self.stored_plugin_message(message_id, &request.message)
                            .await
                    }
                    None => None,
                };
                if stored
                    .as_ref()
                    .is_some_and(crate::domain::IMMessage::plugin_card_unbound)
                {
                    return Err(CoreSdkError::localized(
                        ErrorCode::PermissionDenied,
                        "sdk.plugin.card_unbound",
                    ));
                }
                let detail =
                    ui::prepare_detail(&self.default_app_id, &catalog, &request, stored.as_ref())?;
                // A malformed cursor is refused before anything is sent.
                let input = detail.input(request.cursor.as_deref())?;
                let user_id = user_id.as_deref();
                let card_message_id =
                    Self::card_message_id(request.message_id.as_deref(), stored.as_ref());
                let card = (user_id, card_message_id.as_deref());
                let mut view = self
                    .detail_page(&catalog, &request, &detail, input, card)
                    .await?;
                match previous {
                    Some(previous) if request.refresh => {
                        let wanted = previous.entries();
                        let mut pages = 1;
                        while let Some(cursor) =
                            ui::detail_refresh_continues(&view, wanted, pages).map(str::to_owned)
                        {
                            let input = detail.input(Some(&cursor))?;
                            let page = self
                                .detail_page(&catalog, &request, &detail, input, card)
                                .await?;
                            view.append_page(page);
                            pages += 1;
                        }
                    }
                    Some(mut previous) => {
                        previous.append_page(view);
                        return Ok(previous.into_value());
                    }
                    None => {}
                }
                ui::detail_view(&view)
            })
            .await
    }
    /// One page of a card's detail: the detail operation with `input`, its
    /// result resolved against the detail document. `card` is the signed-in
    /// user and the card message's server id.
    pub(super) async fn detail_page(
        &self,
        catalog: &flare_im_plugin_sdk_protocol::ui::UiCatalog,
        request: &crate::extension::capability::ui::DetailRequest,
        detail: &crate::extension::capability::ui::PreparedDetail,
        input: Value,
        card: (Option<&str>, Option<&str>),
    ) -> Result<flare_im_plugin_sdk_protocol::ui::ResolvedPluginView> {
        use crate::extension::capability::ui;
        let (user_id, message_id) = card;
        let response = match self
            .dispatch_with(
                detail.operation(),
                input,
                request.conversation_id.as_deref(),
                Some(&self.default_app_id),
                user_id,
                message_id,
            )
            .await
            .and_then(CapabilityDispatchResult::fail_if_unsuccessful)
        {
            Ok(response) => response,
            Err(error) => {
                self.after_plugin_error(&error, &request.message.plugin_id)
                    .await;
                return Err(error);
            }
        };
        Ok(ui::detail_page(
            catalog,
            &request.message,
            &response.data,
            &ui::CardPresentation {
                app: &self.default_app_id,
                platform: request.platform,
                kind: flare_im_plugin_sdk_protocol::manifest::UiContributionKind::MessageContent,
                locale: &request.locale,
                viewer: user_id.unwrap_or_default(),
            },
        ))
    }
    /// Whether a plugin card offers "forward": only when the current catalog's
    /// message-content contribution declares `forwardable`. Plugin cards are
    /// bound to their conversation by default, so an unknown card, an
    /// unreadable catalog or a signed-out session all answer `false`.
    pub async fn plugin_card_forwardable(
        &self,
        message: &flare_im_plugin_sdk_protocol::ui::PluginMessage,
    ) -> bool {
        match self.presentation_catalog().await {
            Ok(catalog) => crate::extension::capability::ui::contribution_of(
                &catalog,
                message,
                Some(flare_im_plugin_sdk_protocol::manifest::UiContributionKind::MessageContent),
            )
            .is_some_and(|contribution| contribution.forwardable),
            Err(error) => {
                tracing::debug!(target = "flare_sdk.plugin", %error, "plugin catalog unavailable; forward hidden");
                false
            }
        }
    }
}

/// Operation results carry a posted card reference when Core created one.
pub(super) fn operation_outcome(response: &CapabilityDispatchResult) -> Value {
    let mut outcome = serde_json::json!({"kind": "operation", "response": response});
    if response.success
        && let Some(posted) =
            crate::extension::capability::posted::PostedCard::from_result(&response.data)
    {
        outcome["posted"] = serde_json::json!(posted);
    }
    outcome
}

/// The document of `message`'s card or form, which words its refusals
/// ([`flare_im_plugin_sdk_protocol::ui::UiDocument::errors`]).
fn card_document<'a>(
    catalog: &'a flare_im_plugin_sdk_protocol::ui::UiCatalog,
    message: &flare_im_plugin_sdk_protocol::ui::PluginMessage,
) -> Option<&'a flare_im_plugin_sdk_protocol::ui::UiDocument> {
    crate::extension::capability::ui::plugin_contribution_of(catalog, message, None)
        .map(|(_, contribution)| &contribution.schema)
}

/// A plugin refusal whose code the card or form of `request` words, as the
/// refused result it stands for; any other failure as it is.
fn worded_refusal(
    catalog: &flare_im_plugin_sdk_protocol::ui::UiCatalog,
    request: &crate::extension::capability::ui::InvokeRequest,
    operation: &str,
    error: CoreSdkError,
) -> Result<CapabilityDispatchResult> {
    let message = &request.message;
    let document = card_document(catalog, message);
    let worded = crate::extension::capability::plugin_errors::plugin_rejection_code(&error)
        .filter(|code| document.is_some_and(|d| d.refusal_text(code, &request.locale).is_some()));
    let Some(code) = worded else {
        return Err(error);
    };
    Ok(CapabilityDispatchResult {
        request_id: String::new(),
        success: false,
        plugin_id: message.plugin_id.clone(),
        capability_id: operation.to_owned(),
        data: serde_json::json!({"errorCode": code}),
        error: None,
    })
}

/// `outcome` with the words `message`'s card or form gives its refusal in
/// `locale`, as a page's ([`super::page::refusal_words`]).
fn worded(
    catalog: &flare_im_plugin_sdk_protocol::ui::UiCatalog,
    message: &flare_im_plugin_sdk_protocol::ui::PluginMessage,
    locale: &str,
    outcome: Value,
) -> Value {
    match card_document(catalog, message) {
        Some(document) => super::page::refusal_words(document, locale, outcome),
        None => outcome,
    }
}
