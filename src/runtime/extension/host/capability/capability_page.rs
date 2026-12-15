//! Plugin pages: `CapabilityApi::plugin_page` and page actions.
use serde_json::Value;

use super::presentation::operation_outcome;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::ui_page;
use crate::runtime::extension::host::capability::{
    CapabilityApi, CapabilityDispatchResult, PluginCallFuture,
};
use flare_im_plugin_sdk_protocol::{
    manifest::{UiContribution, UiContributionKind},
    ui::{
        ResolvedPluginView, UiActionContinuation, UiCatalog, UiRenderContext, UiUnavailableReason,
    },
};

/// The page and route an explicit action started from.
pub(super) struct PageContinuationOrigin {
    pub plugin_id: String,
    pub page: String,
    pub platform: flare_im_plugin_sdk_protocol::manifest::ClientPlatform,
    pub conversation_id: Option<String>,
    pub user_gesture: bool,
    pub locale: String,
    pub flow_id: Option<String>,
}

struct PageOperation<'a> {
    request: &'a ui_page::PageActionRequest,
    catalog: &'a UiCatalog,
    plugin: &'a flare_im_plugin_sdk_protocol::ui::ClientPlugin,
    declaration: &'a UiContribution,
    action: &'a flare_im_plugin_sdk_protocol::ui::UiAction,
    viewer: Option<&'a str>,
    operation: &'a str,
    payload: Value,
}

impl CapabilityApi {
    /// A plugin page (a `page` contribution, such as an account overview), resolved like
    /// a card's detail: `{pluginId, page, platform, locale?, arguments?,
    /// conversationId?, filters?, cursor?, previous?, refresh?}` in, a v2 view out (`available`,
    /// `title`, `fields`, `actions`, `menuActions?`, `blocks?`, `inputs?`,
    /// `nextCursor?`, `unavailableReason?`) plus `data`, what it was resolved
    /// against, which a page action passes back, and `bundle: true` when the
    /// page has a web bundle offered to this client
    /// ([`CapabilityApi::bundle_offered`]): the host opens that with
    /// `plugin_bundle_open` and keeps this view as its fallback.
    ///
    /// - `arguments`: the payload of the page target that opened the page
    ///   (`{kind: "host", target: {kind: "page"}, payload}` of an action);
    ///   `{}` from an account entry. The page's source (a declared query) is
    ///   called with its input bound from them; a page without a source is
    ///   resolved against them.
    /// - `conversationId`: the host's conversation route, carried separately
    ///   from business arguments and filters. It is retained on the returned
    ///   page and page navigation. Source data never selects this context;
    ///   Core authorizes current membership on each invocation.
    /// - `filters`: values of the rows block's filter inputs, validated like a
    ///   form and joined to the source input.
    /// - Paging and refresh follow `plugin_detail`: `cursor` (the view's
    ///   `nextCursor`) with `previous` (the view as returned) appends the next
    ///   page to it; `refresh` with `previous` re-reads from the first page
    ///   until at least as many entries and rows as `previous` showed are
    ///   back, the source has no next page, or 10 pages were read.
    /// - The first page and a refresh never fail for an unavailable plugin:
    ///   an unreadable catalog, a disabled, uninstalled or not permitted
    ///   plugin, another platform or an unknown page give an inert view
    ///   (`available: false`, empty title, `unavailableReason`). A next page
    ///   fails instead, and any other failure of the source is an error.
    ///
    /// A page is no card: its calls carry no `messageId` and bind no entity.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_page(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_page_now(request))
    }
    async fn plugin_page_now(&self, request: Value) -> Result<Value> {
        let mut request = ui_page::parse_page(request)?;
        let previous = request
            .previous
            .take()
            .map(ui_page::split_previous)
            .transpose()?;
        self.session_guard
            .run_with_user(|viewer| async move {
                let viewer = viewer.unwrap_or_default();
                self.bind_flow_page(&mut request, &viewer)?;
                let inert = |reason| {
                    ui_page::page_view(
                        &ResolvedPluginView::unavailable_page(reason),
                        None,
                        request.conversation_id.as_deref(),
                    )
                };
                let catalog = match self.fetch_plugin_ui_catalog().await {
                    Ok((_, catalog)) => catalog,
                    Err(error) if error.code() == Some(ErrorCode::NotConnected) => {
                        return Err(error);
                    }
                    Err(_) if request.degrades() => {
                        return inert(UiUnavailableReason::CatalogUnreachable);
                    }
                    Err(error) => return Err(error),
                };
                let context = UiRenderContext {
                    app: &self.default_app_id,
                    platform: request.platform,
                    kind: UiContributionKind::Page,
                    locale: &request.locale,
                    viewer: &viewer,
                    now_ms: ui_page::now_ms(),
                };
                let contribution = match catalog.page(&request.plugin_id, &request.page, &context) {
                    Ok((_, contribution)) => contribution,
                    // A page this client cannot show: the whole-page upgrade
                    // prompt, with the page's title and `minBuild`.
                    Err(UiUnavailableReason::UpgradeRequired) if request.degrades() => {
                        return upgrade_page(&catalog, &request, inert);
                    }
                    Err(reason) if request.degrades() => return inert(reason),
                    Err(_) => {
                        return Err(CoreSdkError::localized(
                            ErrorCode::OperationNotSupported,
                            "sdk.plugin.ui_action_unavailable",
                        ));
                    }
                };
                // The page has a web bundle offered to this client: the host
                // opens it with `plugin_bundle_open` (contributionId = page)
                // and shows no opening state before a declarative page.
                let bundle = self.bundle_offered(&catalog, &request.plugin_id, &request.page);
                let mark = |mut page: Value| {
                    if bundle && let Some(object) = page.as_object_mut() {
                        object.insert("bundle".into(), Value::Bool(true));
                    }
                    page
                };
                let prepared = ui_page::prepare_page(contribution, &request)?;
                // A malformed cursor is refused before anything is sent.
                let input = prepared.input(request.cursor.as_deref())?;
                let resolve = |data: &Value| {
                    contribution
                        .resolve_page(data, &request.locale, &viewer)
                        .ok_or_else(|| {
                            CoreSdkError::localized(
                                ErrorCode::OperationNotSupported,
                                "sdk.plugin.ui_action_unavailable",
                            )
                        })
                };
                let mut first = match self.page_data(&request, &prepared, input, &viewer).await {
                    Ok(data) => data,
                    Err(error) if request.degrades() => match ui_page::inert_reason(&error) {
                        Some(reason) => return inert(reason),
                        None => return Err(error),
                    },
                    Err(error) => return Err(error),
                };
                if let Some(object) = first.as_object_mut() {
                    object.insert(
                        "_session".into(),
                        serde_json::json!({"appId":self.default_app_id,"userId":viewer}),
                    );
                }
                let mut view = resolve(&first)?;
                let data = first;
                match previous {
                    Some((previous, _)) if request.refresh => {
                        let wanted = previous.entries() + previous.rows();
                        self.refresh_page_window(
                            &request, &prepared, &viewer, &mut view, wanted, resolve,
                        )
                        .await?;
                    }
                    Some((mut previous, previous_data)) => {
                        previous.append_page(view);
                        return Ok(mark(ui_page::shown_page_view(
                            previous,
                            previous_data,
                            request.conversation_id.as_deref(),
                        )));
                    }
                    None => {}
                }
                ui_page::page_view(&view, Some(data), request.conversation_id.as_deref()).map(mark)
            })
            .await
    }

    async fn refresh_page_window(
        &self,
        request: &ui_page::PageRequest,
        prepared: &ui_page::PreparedPage,
        viewer: &str,
        view: &mut ResolvedPluginView,
        wanted: usize,
        resolve: impl Fn(&Value) -> Result<ResolvedPluginView>,
    ) -> Result<()> {
        let mut pages = 1;
        while let Some(cursor) = ui_page::refresh_continues(view, wanted, pages).map(str::to_owned)
        {
            let input = prepared.input(Some(&cursor))?;
            let next = self.page_data(request, prepared, input, viewer).await?;
            view.append_page(resolve(&next)?);
            pages += 1;
        }
        Ok(())
    }

    /// One page of the source result (the arguments of a page without a
    /// source). A failure that means the plugin is no longer available
    /// invalidates the catalog like any plugin call.
    async fn page_data(
        &self,
        request: &ui_page::PageRequest,
        prepared: &ui_page::PreparedPage,
        input: Value,
        viewer: &str,
    ) -> Result<Value> {
        let Some(source) = &prepared.source else {
            return Ok(input);
        };
        let viewer = (!viewer.is_empty()).then_some(viewer);
        match self
            .dispatch_with(
                &source.operation,
                input,
                request.conversation_id.as_deref(),
                Some(&self.default_app_id),
                viewer,
                None,
            )
            .await
            .and_then(CapabilityDispatchResult::fail_if_unsuccessful)
        {
            Ok(response) => {
                let mut data = response.data;
                if let Some(slot) = &source.command_slot {
                    let journal = self
                        .page_journal(&request.plugin_id, slot, viewer.unwrap_or_default())
                        .await?;
                    let object = data
                        .as_object_mut()
                        .ok_or_else(|| CoreSdkError::system("page source must be an object"))?;
                    object.insert("journal".into(), journal);
                }
                Ok(data)
            }
            Err(error) => {
                self.after_plugin_error(&error, &request.plugin_id).await;
                Err(error)
            }
        }
    }

    /// A page action (`plugin_ui_invoke` with `page` instead of `message`):
    /// checked and bound by [`ui_page::prepare_page_action`], then an
    /// operation target is dispatched without `messageId` (Core's card binding
    /// guard concerns card calls only); page and native targets come back to
    /// the host as `{kind: "host", target, payload}` (a page target's payload
    /// is the next page's `arguments`).
    pub(super) async fn invoke_page_action(&self, request: Value) -> Result<Value> {
        use crate::extension::capability::ui::PreparedAction;
        use flare_im_plugin_sdk_protocol::ui::UiActionTarget;
        let request = ui_page::parse_page_action(request)?;
        self.session_guard
            .run_with_user(|user_id| async move {
                let (_, catalog) = self.fetch_plugin_ui_catalog().await.map_err(|error| {
                    if request.user_gesture
                        && self.link_status.is_some()
                        && !self.link_is_online()
                        && matches!(error.code(), Some(ErrorCode::NotConnected | ErrorCode::ServiceUnavailable))
                    {
                        CoreSdkError::localized(ErrorCode::NotConnected, "sdk.plugin.offline")
                    } else {
                        error
                    }
                })?;
                let context = UiRenderContext {
                    app: &self.default_app_id,
                    platform: request.platform,
                    kind: UiContributionKind::Page,
                    locale: "",
                    viewer: user_id.as_deref().unwrap_or_default(),
                    now_ms: ui_page::now_ms(),
                };
                let (plugin, declaration) = catalog
                    .page(&request.page.plugin_id, &request.page.page, &context)
                    .map_err(ui_page::page_admission_unavailable)?;
                let action = declaration
                    .schema
                    .actions
                    .iter()
                    .find(|a| a.id == request.action_id)
                    .cloned()
                    .ok_or_else(|| CoreSdkError::system("page action missing"))?;
                let has_password = declaration.schema.inputs.iter().any(|i| {
                    action.form.contains(&i.id)
                        && i.kind == flare_im_plugin_sdk_protocol::ui::UiInputKind::Password
                });
                if has_password && action.command.is_some() {
                    return Err(CoreSdkError::system(
                        "password inputs cannot enter durable commands",
                    ));
                }
                if (action.command.is_some() || has_password)
                    && request.data.as_ref().is_none_or(|d| {
                        d["_session"]["appId"] != self.default_app_id
                            || d["_session"]["userId"].as_str() != user_id.as_deref()
                    })
                {
                    return Err(CoreSdkError::localized(
                        ErrorCode::NotConnected,
                        "sdk.plugin_command.session_changed",
                    ));
                }
                match ui_page::prepare_page_action(
                    &self.default_app_id,
                    &catalog,
                    &request,
                    &self.plugin_client().native,
                )? {
                    PreparedAction::FormErrors(errors) => {
                        Ok(serde_json::json!({"kind":"formErrors","errors":errors}))
                    }
                    PreparedAction::Reauthenticate(payload) => {
                        self.run_declared_reauthentication(
                            &catalog,
                            super::sensitive::DeclaredReauthentication {
                                plugin_id: &request.page.plugin_id,
                                contribution_id: &request.page.page,
                                action_id: &request.action_id,
                                platform: request.platform,
                                locale: &request.locale,
                                viewer: user_id.as_deref(),
                                conversation: request.conversation_id.as_deref(),
                                message: None,
                            },
                            crate::runtime::extension::host::capability_host::HostReply(payload),
                        ).await
                    }
                    PreparedAction::Ready {
                        target: UiActionTarget::Operation { operation },
                        payload,
                        ..
                    } => {
                        self.invoke_page_operation(PageOperation {
                            request: &request,
                            catalog: &catalog,
                            plugin,
                            declaration,
                            action: &action,
                            viewer: user_id.as_deref(),
                            operation: &operation,
                            payload,
                        })
                        .await
                    }
                    PreparedAction::Ready { target: target @ (UiActionTarget::Flow { .. } | UiActionTarget::Complete { .. }), payload, .. } => {
                        self.invoke_flow_action(&request, &action, target, payload, user_id.as_deref().unwrap_or_default()).await
                    }
                    PreparedAction::Ready {
                        target, payload, ..
                    } => Ok(ui_page::page_navigation(
                        serde_json::json!({"kind":"host","target":target,"payload":payload}),
                        request.conversation_id.as_deref(),
                    )),
                }
            })
            .await
    }

    async fn invoke_page_operation(&self, call: PageOperation<'_>) -> Result<Value> {
        let PageOperation {
            request,
            catalog,
            plugin,
            declaration,
            action,
            viewer,
            operation,
            payload,
        } = call;
        if plugin.transient_operations.contains(operation)
            || plugin.user_http_route(operation).is_none()
        {
            return Err(CoreSdkError::localized(
                ErrorCode::PermissionDenied,
                "sdk.plugin.ui_action_unavailable",
            ));
        }
        let conversation = request.conversation_id.as_deref();
        let (response, continuation) = if let Some(sealed) = plugin.sealed_operations.get(operation)
        {
            if action.command.is_some() {
                return Err(crate::extension::capability::ui::invalid());
            }
            let command_id = uuid::Uuid::new_v4().to_string();
            let response = self
                .run_declared_sealed(
                    super::sensitive::SensitiveCall {
                        plugin_id: &plugin.plugin_id,
                        operation,
                        viewer: viewer.ok_or_else(|| {
                            CoreSdkError::localized(
                                ErrorCode::NotConnected,
                                "sdk.capability.session_required",
                            )
                        })?,
                        conversation,
                        message: None,
                    },
                    &plugin.version,
                    sealed,
                    &request.locale,
                    payload,
                    &command_id,
                )
                .await;
            match response {
                Ok(response) => (response, action.continuation.clone()),
                Err(error) => return super::sensitive::declared_sealed_error(error, &command_id),
            }
        } else if let Some(policy) = &action.command {
            self.page_command(
                crate::runtime::extension::host::page_command::PageCommandCall {
                    plugin: &request.page.plugin_id,
                    catalog,
                    viewer: viewer.unwrap_or_default(),
                    operation,
                    payload,
                    conversation,
                    message_id: None,
                    policy,
                    continuation: action.continuation.clone(),
                },
            )
            .await?
        } else {
            let response = match self
                .dispatch_with(
                    operation,
                    payload,
                    conversation,
                    Some(&self.default_app_id),
                    viewer,
                    None,
                )
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    self.after_plugin_error(&error, &request.page.plugin_id)
                        .await;
                    // A business refusal the page words comes back as a
                    // refusal with those words, as a page command's does.
                    if let Some(code) =
                        crate::extension::capability::plugin_errors::plugin_rejection_code(&error)
                        && declaration
                            .schema
                            .refusal_text(code, &request.locale)
                            .is_some()
                    {
                        let refused = CapabilityDispatchResult {
                            request_id: String::new(),
                            success: false,
                            plugin_id: request.page.plugin_id.clone(),
                            capability_id: operation.to_owned(),
                            data: serde_json::json!({"errorCode": code}),
                            error: None,
                        };
                        return Ok(refusal_words(
                            &declaration.schema,
                            &request.locale,
                            operation_outcome(&refused),
                        ));
                    }
                    return Err(error);
                }
            };
            (response, action.continuation.clone())
        };
        let origin = PageContinuationOrigin {
            plugin_id: request.page.plugin_id.clone(),
            page: request.page.page.clone(),
            platform: request.platform,
            conversation_id: request.conversation_id.clone(),
            user_gesture: request.user_gesture,
            locale: request.locale.clone(),
            flow_id: request.flow_id.clone(),
        };
        self.continue_page_action(catalog, &origin, viewer, response, continuation)
            .await
    }
}

/// `outcome` with the words `document` gives its refusal as `message`
/// ([`flare_im_plugin_sdk_protocol::ui::UiDocument::errors`], in `locale`): an
/// operation outcome whose response is a refusal (`success: false`) with
/// the plugin's code at `data.errorCode`. Any other outcome, or a code the
/// document does not word, goes back unchanged and the host says its own
/// line (docs/plugin-experience.md R8).
pub(crate) fn refusal_words(
    document: &flare_im_plugin_sdk_protocol::ui::UiDocument,
    locale: &str,
    mut outcome: Value,
) -> Value {
    let words = (outcome["kind"] == "operation" && outcome["response"]["success"] == false)
        .then(|| outcome["response"]["data"]["errorCode"].as_str())
        .flatten()
        .and_then(|code| document.refusal_text(code, locale));
    if let Some(words) = words {
        outcome["message"] = Value::String(words);
    }
    outcome
}

impl CapabilityApi {
    async fn continue_page_action(
        &self,
        catalog: &flare_im_plugin_sdk_protocol::ui::UiCatalog,
        origin: &PageContinuationOrigin,
        viewer: Option<&str>,
        mut response: CapabilityDispatchResult,
        continuation: Option<UiActionContinuation>,
    ) -> Result<Value> {
        let viewer = viewer.unwrap_or_default();
        let context = UiRenderContext {
            app: &self.default_app_id,
            platform: origin.platform,
            kind: UiContributionKind::Page,
            locale: &origin.locale,
            viewer,
            now_ms: ui_page::now_ms(),
        };
        let mut continuation = match continuation {
            Some(UiActionContinuation::Page(next)) => Some(next),
            Some(UiActionContinuation::Flow(next)) if response.success => {
                return self
                    .continue_through_flow(origin, viewer, &next, &response.data)
                    .await;
            }
            _ => None,
        };
        let conversation = origin.conversation_id.as_deref();
        // The page whose action `response` answers: its words go with a refusal.
        let mut answered = (origin.plugin_id.clone(), origin.page.clone());
        // A successful explicit operation may continue through one declared
        // durable action. Read fresh target truth, recheck its current grant,
        // and persist the command before dispatch. Secrets remain
        // solely in the initiating non-journalled request.
        if response.success
            && let Some(transition) = continuation.as_ref()
            && let Some(action_id) = transition.action_id.as_deref()
        {
            match self
                .follow_page_action(catalog, origin, &context, transition, action_id, &response)
                .await?
            {
                PageFollowup::Completed {
                    plugin,
                    result,
                    transition: next,
                } => {
                    answered = (plugin, transition.page.clone());
                    response = result;
                    continuation = next.map(|transition| *transition);
                }
                PageFollowup::Navigate(view) => return Ok(view),
            }
        }
        if response.success
            && let Some(next) = continuation
                .and_then(|t| t.resolve(&response.data).ok())
                .flatten()
        {
            let target_plugin = next["target"]["pluginId"]
                .as_str()
                .unwrap_or(&origin.plugin_id);
            let target_page = next["target"]["page"].as_str().unwrap_or_default();
            if catalog.page(target_plugin, target_page, &context).is_ok() {
                return Ok(ui_page::page_navigation(next, conversation));
            }
        }
        let outcome = operation_outcome(&response);
        let Ok((plugin, page)) = catalog.page(&answered.0, &answered.1, &context) else {
            return Ok(outcome);
        };
        let mut outcome = refusal_words(&page.schema, &origin.locale, outcome);
        if !response.success
            && outcome.get("message").is_none()
            && let Some(code) = response.data["errorCode"].as_str()
            && let Some(message) = plugin
                .errors
                .iter()
                .find(|error| error.code == code)
                .and_then(|error| error.message(&origin.locale))
        {
            outcome["message"] = Value::String(message.to_owned());
        }
        Ok(outcome)
    }

    async fn follow_page_action(
        &self,
        catalog: &UiCatalog,
        origin: &PageContinuationOrigin,
        context: &UiRenderContext<'_>,
        transition: &flare_im_plugin_sdk_protocol::ui::UiPageTransition,
        action_id: &str,
        response: &CapabilityDispatchResult,
    ) -> Result<PageFollowup> {
        use crate::extension::capability::ui::PreparedAction;
        use flare_im_plugin_sdk_protocol::ui::UiActionTarget;
        let viewer = context.viewer;
        let conversation = origin.conversation_id.as_deref();
        let next = transition
            .resolve(&response.data)
            .map_err(|_| CoreSdkError::system("invalid operation continuation"))?
            .ok_or_else(|| CoreSdkError::system("continuation unavailable"))?;
        let plugin = transition.plugin_id.as_deref().unwrap_or(&origin.plugin_id);
        let (_, target) = catalog
            .page(plugin, &transition.page, context)
            .map_err(|_| {
                CoreSdkError::localized(
                    ErrorCode::OperationNotSupported,
                    "sdk.plugin.ui_action_unavailable",
                )
            })?;
        let (follow, policy) = continuation_submit_policy(target, action_id)?;
        let data = self
            .load_continuation_action(
                ContinuationPage {
                    plugin,
                    transition,
                    target,
                    origin,
                    conversation,
                    viewer,
                    action_id,
                },
                &next["payload"],
            )
            .await?;
        let call = ui_page::parse_page_action(serde_json::json!({
            "page":{"pluginId":plugin,"page":transition.page},"platform":origin.platform,
            "conversationId":conversation,
            "actionId":action_id,"userGesture":origin.user_gesture,"data":data,
        }))?;
        let PreparedAction::Ready {
            target: UiActionTarget::Operation { operation },
            mut payload,
            ..
        } = ui_page::prepare_page_action(
            &self.default_app_id,
            catalog,
            &call,
            &self.plugin_client().native,
        )?
        else {
            return Err(CoreSdkError::system("invalid continuation action"));
        };
        // A declared continuation may carry the stable identity of
        // its accepted source result. Repeated submissions
        // then prepare the same durable command, including when two
        // calls race before either observes a pending journal row.
        if let Some(command) = next["payload"].get("commandId") {
            if payload.get("commandId").is_some_and(|old| old != command) {
                return Err(CoreSdkError::system(
                    "continuation command identity changed",
                ));
            }
            payload["commandId"] = command.clone();
        }
        let follow_conversation = call.conversation_id.as_deref();
        let followed = self
            .page_command(
                crate::runtime::extension::host::page_command::PageCommandCall {
                    plugin,
                    catalog,
                    viewer,
                    operation: &operation,
                    payload,
                    conversation: follow_conversation,
                    message_id: None,
                    policy,
                    continuation: follow.continuation.clone(),
                },
            )
            .await;
        match followed {
            Ok((result, next)) => {
                let transition = next.and_then(|next| match next {
                    UiActionContinuation::Page(mut next) => {
                        next.plugin_id.get_or_insert_with(|| plugin.to_owned());
                        Some(Box::new(next))
                    }
                    UiActionContinuation::Flow(_) => None,
                });
                Ok(PageFollowup::Completed {
                    plugin: plugin.to_owned(),
                    result,
                    transition,
                })
            }
            // The submit may have committed. Open its own journal and recovery page.
            Err(_) => Ok(PageFollowup::Navigate(ui_page::page_navigation(
                serde_json::json!({"kind":"host","target":{"kind":"page","pluginId":plugin,"page":transition.page},"payload":next["payload"]}),
                conversation,
            ))),
        }
    }

    async fn load_continuation_action(
        &self,
        page: ContinuationPage<'_>,
        arguments: &Value,
    ) -> Result<Value> {
        let ContinuationPage {
            plugin,
            transition,
            target,
            origin,
            conversation,
            viewer,
            action_id,
        } = page;
        let target_request = ui_page::parse_page(serde_json::json!({
            "pluginId":plugin,"page":transition.page,"platform":origin.platform,
            "conversationId":conversation,
            "arguments":arguments,
        }))?;
        let prepared = ui_page::prepare_page(target, &target_request)?;
        let mut data = self
            .page_data(&target_request, &prepared, prepared.input(None)?, viewer)
            .await?;
        data["_session"] = serde_json::json!({"appId":self.default_app_id,"userId":(!viewer.is_empty()).then_some(viewer)});
        // Hidden or otherwise unavailable actions never become executable
        // merely because a source plugin named them.
        let view = target
            .resolve_page(&data, "", viewer)
            .ok_or_else(|| CoreSdkError::system("continuation page unavailable"))?;
        if !view.actions.iter().any(|a| a.id == action_id) {
            return Err(CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "sdk.plugin.ui_action_unavailable",
            ));
        }
        Ok(data)
    }
}

enum PageFollowup {
    Completed {
        plugin: String,
        result: CapabilityDispatchResult,
        transition: Option<Box<flare_im_plugin_sdk_protocol::ui::UiPageTransition>>,
    },
    Navigate(Value),
}

struct ContinuationPage<'a> {
    plugin: &'a str,
    transition: &'a flare_im_plugin_sdk_protocol::ui::UiPageTransition,
    target: &'a UiContribution,
    origin: &'a PageContinuationOrigin,
    conversation: Option<&'a str>,
    viewer: &'a str,
    action_id: &'a str,
}

fn upgrade_page(
    catalog: &UiCatalog,
    request: &ui_page::PageRequest,
    inert: impl FnOnce(UiUnavailableReason) -> Result<Value>,
) -> Result<Value> {
    match ui_page::upgrade_placeholder(catalog, &request.plugin_id, &request.page) {
        Some(placeholder) => ui_page::page_view(
            &ResolvedPluginView::upgrade_required_entry(placeholder, &request.locale),
            None,
            request.conversation_id.as_deref(),
        ),
        None => inert(UiUnavailableReason::UpgradeRequired),
    }
}

fn continuation_submit_policy<'a>(
    target: &'a UiContribution,
    action_id: &str,
) -> Result<(
    &'a flare_im_plugin_sdk_protocol::ui::UiAction,
    &'a flare_im_plugin_sdk_protocol::ui::UiPageCommand,
)> {
    let follow = target
        .schema
        .actions
        .iter()
        .find(|a| a.id == action_id)
        .ok_or_else(|| CoreSdkError::system("continuation action missing"))?;
    let Some(policy) = follow
        .command
        .as_ref()
        .filter(|p| p.mode == flare_im_plugin_sdk_protocol::ui::UiPageCommandMode::Submit)
    else {
        return Err(CoreSdkError::system(
            "continuation must be a durable submit",
        ));
    };
    if !follow.form.is_empty()
        || follow.confirm.is_some()
        || follow.continuation.as_ref().is_some_and(
            |t| !matches!(t, UiActionContinuation::Page(page) if page.action_id.is_none()),
        )
    {
        return Err(CoreSdkError::system(
            "continuation cannot collect consent or chain",
        ));
    }
    Ok((follow, policy))
}
