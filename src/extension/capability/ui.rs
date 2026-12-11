//! Binding-neutral UI evaluation. Native adapters render the result through the
//! design kit and execute only a returned target after explicit host consent.
#[cfg(test)]
#[path = "../../../tests/unit/extension/capability/ui_scan_tests.rs"]
mod scan_tests;
use crate::error::{CoreSdkError, ErrorCode, Result};
use flare_im_plugin_sdk_protocol::{
    manifest::{ClientPlatform, UiContribution, UiContributionKind},
    state::SharedState,
    ui::{
        ClientPlugin, NativeCapability, PluginMessage, PluginMessageState, ResolvedPluginView,
        ResolvedUiBlock, UiActionTarget, UiCatalog, UiDetail, UiFormError, UiRenderContext,
        UiStateLayers, UiUnavailablePlugin, UiUnavailableReason, UiVocabulary,
        lenient::{Prepared, prepare_contribution},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

#[path = "ui_entries.rs"]
mod entries;
pub use entries::{PluginAccountEntry, PluginComposerAction, PluginScanHandler};
pub(crate) use entries::{
    account_entries, admitted_composer_paths, composer_actions, parse_composer_actions,
    scan_handlers,
};
/// A host-supplied catalog stays raw until it is read with the host
/// profile's vocabulary ([`host_catalog`]).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResolveRequest {
    catalog: Value,
    message: PluginMessage,
    platform: ClientPlatform,
    #[serde(default)]
    locale: String,
    /// Signed-in user, set by the SDK session; never taken from plugin payload.
    #[serde(default)]
    viewer: String,
    #[serde(default)]
    kind: Option<UiContributionKind>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActionRequest {
    catalog: Value,
    platform: ClientPlatform,
    plugin_id: String,
    contribution_id: String,
    action_id: String,
    user_gesture: bool,
    payload: Value,
}
pub(crate) fn invalid() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.plugin.invalid_ui_request")
}
/// The device clock. Every catalog evaluated here has had its validity moved
/// onto it first ([`localize_validity`]).
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
/// Moves a catalog's `validUntilMs`, the server's clock, onto the device clock
/// the evaluation here compares it with: a device clock running ahead of the
/// server must not expire the catalog early, nor one behind keep it late.
pub(crate) fn localize_validity(
    catalog: &mut UiCatalog,
    clock: &dyn crate::domain::link::port::Clock,
) {
    catalog.valid_until_ms = catalog.valid_until_ms.saturating_sub(clock.offset_ms());
}
fn bounded(value: &Value) -> Result<()> {
    if serde_json::to_vec(value).map_err(|_| invalid())?.len() > 2 * 1024 * 1024 {
        return Err(invalid());
    }
    Ok(())
}
/// Network orchestration inputs never accept a caller-provided catalog, app
/// or actor. Every click refreshes the authenticated catalog in CapabilityApi.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PresentRequest {
    pub message: PluginMessage,
    pub platform: ClientPlatform,
    #[serde(default)]
    pub locale: String,
    #[serde(default)]
    pub kind: Option<UiContributionKind>,
    /// Message the card belongs to (server id or client message id). Its stored
    /// plugin state is overlaid on the payload before resolving.
    #[serde(default)]
    pub message_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InvokeRequest {
    pub message: PluginMessage,
    pub platform: ClientPlatform,
    pub action_id: String,
    pub user_gesture: bool,
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Message the action came from. Only then is a returned `data.messageState`
    /// written back to that message.
    #[serde(default)]
    pub message_id: Option<String>,
    /// Values of the action's `form`, keyed by input id; validated before any
    /// request is sent.
    #[serde(default)]
    pub form_values: Option<Value>,
    /// Option indices chosen in the choices block that owns the action.
    #[serde(default)]
    pub selection: Option<Vec<u32>>,
    /// The app language: a refusal the card or form words comes back in it.
    #[serde(default)]
    pub locale: String,
}
/// "View all" of a message card: the contribution's detail operation, bound
/// from the card data, then its detail document resolved against the result.
/// A paged detail (`cursorPath`) takes the next page with `cursor`, the
/// `nextCursor` of the view shown so far, and `previous`, that view itself:
/// the page is appended to it here, so hosts never merge pages themselves.
/// `refresh` with `previous` re-reads the shown view from its first page and
/// keeps the pages it had loaded ([`MAX_DETAIL_REFRESH_PAGES`]).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DetailRequest {
    pub message: PluginMessage,
    pub platform: ClientPlatform,
    #[serde(default)]
    pub locale: String,
    pub user_gesture: bool,
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Message the card belongs to; its state layers feed the detail input.
    #[serde(default)]
    pub message_id: Option<String>,
    /// The page after this cursor (the shown view's `nextCursor`); absent for
    /// the first page.
    #[serde(default)]
    pub cursor: Option<String>,
    /// The view shown so far, exactly as an earlier call returned it. With
    /// `cursor` the page is appended to it; with `refresh` it is the view to
    /// bring up to date. Without either only the page comes back. Kept as
    /// JSON ([`flare_im_plugin_sdk_protocol::ui::ShownPluginView`]).
    #[serde(default)]
    pub previous: Option<Value>,
    /// Re-read `previous` (required) from the first page, following the
    /// cursors until the entries are at least as many as `previous` showed,
    /// the detail has no next page, or [`MAX_DETAIL_REFRESH_PAGES`] pages were
    /// read; the merged view replaces `previous`. Not with `cursor`.
    #[serde(default)]
    pub refresh: bool,
}
/// Pages one detail refresh reads at most, the first included: a sheet that
/// had loaded more comes back with `nextCursor` to load the rest on demand.
pub(crate) const MAX_DETAIL_REFRESH_PAGES: usize = 10;
fn valid_locale(locale: &str) -> bool {
    locale.len() <= 32 && !locale.chars().any(char::is_control)
}
fn valid_message_id(id: &Option<String>) -> bool {
    id.as_deref().is_none_or(|id| {
        !id.is_empty()
            && id.len() <= 256
            && !id.chars().any(|c| c.is_control() || c.is_whitespace())
    })
}
pub(crate) fn parse_present(request: Value) -> Result<PresentRequest> {
    bounded(&request)?;
    let parsed: PresentRequest =
        crate::domain::content::policy::json::from_value(request).map_err(|_| invalid())?;
    parsed.message.validate().map_err(|_| invalid())?;
    if !valid_message_id(&parsed.message_id) || !valid_locale(&parsed.locale) {
        return Err(invalid());
    }
    Ok(parsed)
}
pub(crate) fn parse_detail(request: Value) -> Result<DetailRequest> {
    bounded(&request)?;
    let parsed: DetailRequest =
        crate::domain::content::policy::json::from_value(request).map_err(|_| invalid())?;
    parsed.message.validate().map_err(|_| invalid())?;
    if !valid_message_id(&parsed.message_id)
        || !valid_locale(&parsed.locale)
        || parsed
            .conversation_id
            .as_ref()
            .is_some_and(|id| !flare_im_plugin_sdk_protocol::resource::valid_resource_id(id))
        // A page is appended to the view it follows, never to nothing; a
        // refresh re-reads a shown view from its first page.
        || (parsed.previous.is_some() && parsed.cursor.is_none() && !parsed.refresh)
        || (parsed.refresh && (parsed.previous.is_none() || parsed.cursor.is_some()))
    {
        return Err(invalid());
    }
    Ok(parsed)
}
pub(crate) fn parse_invoke(request: Value) -> Result<InvokeRequest> {
    bounded(&request)?;
    let parsed: InvokeRequest =
        crate::domain::content::policy::json::from_value(request).map_err(|_| invalid())?;
    parsed.message.validate().map_err(|_| invalid())?;
    if parsed
        .conversation_id
        .as_ref()
        .is_some_and(|id| !flare_im_plugin_sdk_protocol::resource::valid_resource_id(id))
        || !valid_message_id(&parsed.message_id)
        || !valid_locale(&parsed.locale)
    {
        return Err(invalid());
    }
    Ok(parsed)
}
/// What a host prompt calls `plugin_id` in `locale`: the title of its "Me"
/// entry, else of its first page, else the id itself.
pub(crate) fn plugin_display_name(
    catalog: Option<&UiCatalog>,
    plugin_id: &str,
    locale: &str,
) -> String {
    let contributions = catalog
        .and_then(|catalog| catalog.plugins.iter().find(|p| p.plugin_id == plugin_id))
        .map(|plugin| plugin.extensions.contributions.as_slice())
        .unwrap_or_default();
    [UiContributionKind::AccountEntry, UiContributionKind::Page]
        .iter()
        .find_map(|kind| contributions.iter().find(|c| &c.kind == kind))
        .map(|c| c.schema.localized_title(locale).trim().to_owned())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| plugin_id.to_owned())
}

/// The catalog in a `flare.plugin.ui.catalog` result, read plugin by plugin
/// with `vocabulary`, the host profile's (engine ∩ kit, native ∩ allowlist),
/// so what this client cannot render costs only itself:
/// - every contribution is read through [`prepare_contribution`] first: what
///   the vocabulary does not know is taken out (blocks that are not
///   `required`, unknown formats and renderers, actions the client cannot
///   run); a contribution that still cannot be read, and Core's own upgrade
///   placeholder, is kept as an upgrade placeholder (`upgrade`), which
///   resolves to `upgrade_required`; one whose identity does not read (an
///   unknown kind, no id) is dropped;
/// - a plugin whose own fields do not parse is dropped and listed in
///   `unavailable` as `incompatible_version` (when its id is readable);
/// - an `unavailable` entry that does not parse is dropped.
///
/// `None` when the envelope itself (app, version, validity, plugin list)
/// is unreadable.
pub(crate) fn parse_catalog(data: &Value, vocabulary: &UiVocabulary) -> Option<UiCatalog> {
    let object = data.as_object()?;
    let mut catalog = UiCatalog {
        app_id: object.get("appId")?.as_str()?.to_owned(),
        version: object.get("version")?.as_u64()?,
        valid_until_ms: object.get("validUntilMs")?.as_i64()?,
        plugins: Vec::new(),
        unavailable: object
            .get("unavailable")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        crate::domain::content::policy::json::from_value(item.clone()).ok()
                    })
                    .collect()
            })
            .unwrap_or_default(),
    };
    for raw in object.get("plugins")?.as_array()? {
        // The plugin is read without its contributions, which are read one by one.
        let mut shell = raw.clone();
        let contributions = shell
            .pointer_mut("/extensions/contributions")
            .and_then(Value::as_array_mut)
            .map(std::mem::take)
            .unwrap_or_default();
        match crate::domain::content::policy::json::from_value::<ClientPlugin>(shell) {
            Ok(mut plugin) => {
                let (mut upgrades, mut dropped) = (0usize, 0usize);
                for contribution in &contributions {
                    let prepared = if contribution["kind"] == UiContributionKind::Flow.name() {
                        // A journey declares schemas and an entry page, with no UI document.
                        if vocabulary.kinds.contains(UiContributionKind::Flow.name()) {
                            crate::domain::content::policy::json::from_value(contribution.clone())
                                .map(Prepared::Ready)
                                .unwrap_or(Prepared::Dropped)
                        } else {
                            Prepared::Dropped
                        }
                    } else {
                        prepare_contribution(contribution, vocabulary)
                    };
                    match prepared {
                        Prepared::Ready(contribution) => {
                            plugin.extensions.contributions.push(contribution);
                        }
                        Prepared::Upgrade(contribution) => {
                            upgrades += 1;
                            plugin.extensions.contributions.push(contribution);
                        }
                        Prepared::Dropped => dropped += 1,
                    }
                }
                if dropped > 0 {
                    tracing::warn!(
                        target: "flare_sdk.plugin",
                        plugin_id = %plugin.plugin_id,
                        dropped,
                        "plugin catalog: contributions this client cannot identify were dropped"
                    );
                }
                if upgrades > 0 {
                    tracing::debug!(
                        target: "flare_sdk.plugin",
                        plugin_id = %plugin.plugin_id,
                        upgrades,
                        "plugin catalog: contributions shown as upgrade required"
                    );
                }
                catalog.plugins.push(plugin);
            }
            Err(_) => {
                let plugin_id = raw.get("pluginId").and_then(Value::as_str);
                tracing::warn!(
                    target: "flare_sdk.plugin",
                    plugin_id = plugin_id.unwrap_or_default(),
                    "plugin catalog: a plugin this client cannot read was dropped"
                );
                if let Some(plugin_id) = plugin_id.filter(|id| {
                    !id.is_empty()
                        && id.len() <= 128
                        && !catalog.unavailable.iter().any(|p| p.plugin_id == *id)
                }) {
                    catalog.unavailable.push(UiUnavailablePlugin {
                        plugin_id: plugin_id.to_owned(),
                        reason: UiUnavailableReason::IncompatibleVersion,
                    });
                }
            }
        }
    }
    Some(catalog)
}

/// The catalog a host hands back in a request, read like [`parse_catalog`]
/// with the same vocabulary: hosts keep the raw `plugin_ui_catalog` result,
/// so what this client cannot read costs only that plugin or contribution
/// here too. Only an unreadable envelope refuses the request.
fn host_catalog(
    raw: &Value,
    vocabulary: &UiVocabulary,
    clock: &dyn crate::domain::link::port::Clock,
) -> Result<UiCatalog> {
    let mut catalog = parse_catalog(raw, vocabulary).ok_or_else(invalid)?;
    localize_validity(&mut catalog, clock);
    Ok(catalog)
}

/// `vocabulary` is the host profile's: the catalog in the request is read
/// with it.
pub(crate) fn resolve(
    app: &str,
    request: Value,
    clock: &dyn crate::domain::link::port::Clock,
    vocabulary: &UiVocabulary,
) -> Result<Value> {
    bounded(&request)?;
    let request: ResolveRequest =
        crate::domain::content::policy::json::from_value(request).map_err(|_| invalid())?;
    let catalog = host_catalog(&request.catalog, vocabulary, clock)?;
    serde_json::to_value(catalog.resolve_with_context(
        &request.message,
        flare_im_plugin_sdk_protocol::ui::UiRenderContext {
            app,
            platform: request.platform,
            kind: request.kind.unwrap_or(UiContributionKind::MessageContent),
            locale: &request.locale,
            viewer: &request.viewer,
            now_ms: now_ms(),
        },
    ))
    .map_err(|_| invalid())
}
/// `vocabulary` and `native` are the host profile's: the catalog in the
/// request is read with the one, a native target is offered only within the
/// other.
pub(crate) fn action(
    app: &str,
    request: Value,
    clock: &dyn crate::domain::link::port::Clock,
    vocabulary: &UiVocabulary,
    native: &BTreeSet<NativeCapability>,
) -> Result<Value> {
    bounded(&request)?;
    let request: ActionRequest =
        crate::domain::content::policy::json::from_value(request).map_err(|_| invalid())?;
    let catalog = host_catalog(&request.catalog, vocabulary, clock)?;
    let target = catalog
        .action(
            app,
            &request.plugin_id,
            &request.contribution_id,
            &request.action_id,
            request.platform,
            native,
            request.user_gesture,
            now_ms(),
        )
        .map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "sdk.plugin.ui_action_unavailable",
            )
        })?;
    let action = catalog
        .plugins
        .iter()
        .find(|p| p.plugin_id == request.plugin_id)
        .and_then(|p| {
            p.extensions
                .contributions
                .iter()
                .find(|c| c.id == request.contribution_id)
        })
        .and_then(|c| c.schema.actions.iter().find(|a| a.id == request.action_id))
        .ok_or_else(invalid)?;
    let payload = flare_im_plugin_sdk_protocol::ui::bind_action_input(action, &request.payload)
        .map_err(|_| invalid())?;
    Ok(serde_json::json!({"target":target,"payload":payload}))
}

/// The contribution a card of `message` resolves through, on a client surface.
pub(crate) fn contribution_of<'a>(
    catalog: &'a UiCatalog,
    message: &PluginMessage,
    kind: Option<UiContributionKind>,
) -> Option<&'a UiContribution> {
    plugin_contribution_of(catalog, message, kind).map(|(_, contribution)| contribution)
}

/// [`contribution_of`] with the plugin that declares it, whose
/// [`ClientPlugin::document_data`] is the data the document is resolved,
/// validated and bound against.
pub(crate) fn plugin_contribution_of<'a>(
    catalog: &'a UiCatalog,
    message: &PluginMessage,
    kind: Option<UiContributionKind>,
) -> Option<(&'a ClientPlugin, &'a UiContribution)> {
    let plugin = catalog
        .plugins
        .iter()
        .find(|p| p.plugin_id == message.plugin_id)?;
    let contribution = plugin.extensions.contributions.iter().find(|c| {
        c.id == message.contribution_id
            && c.schema_version == message.schema_version
            && kind.is_none_or(|kind| c.kind == kind)
    })?;
    Some((plugin, contribution))
}

/// The two state layers stored on a card's message: the shared layer from Core
/// and the viewer's local layer. The shared layer's entity defaults to the
/// card's own (history carries values and version only). `unbound` is Core's
/// mark on a card that is not the one bound to its entity.
#[derive(Default)]
pub(crate) struct CardState {
    pub shared: Option<SharedState>,
    pub local: Option<PluginMessageState>,
    pub unbound: bool,
}
impl CardState {
    pub fn of(stored: Option<&crate::domain::IMMessage>, entity: Option<&str>) -> Self {
        Self {
            shared: stored.and_then(|m| m.plugin_shared_state(entity)),
            local: stored.and_then(crate::domain::IMMessage::plugin_message_state),
            unbound: stored.is_some_and(crate::domain::IMMessage::plugin_card_unbound),
        }
    }
    pub fn layers(&self) -> UiStateLayers<'_> {
        UiStateLayers {
            shared: self.shared.as_ref(),
            local: self.local.as_ref(),
        }
    }
}

pub(crate) struct CardPresentation<'a> {
    pub app: &'a str,
    pub platform: ClientPlatform,
    pub kind: UiContributionKind,
    pub locale: &'a str,
    pub viewer: &'a str,
}
impl CardPresentation<'_> {
    fn context(&self) -> UiRenderContext<'_> {
        UiRenderContext {
            app: self.app,
            platform: self.platform,
            kind: self.kind,
            locale: self.locale,
            viewer: self.viewer,
            now_ms: now_ms(),
        }
    }
}

/// The v2 view of a card over its state layers (`payload ← shared ← local`),
/// plus `data`, the data it was resolved against, while the view is available:
/// the merged card data, or `{"config": ...}` for a composer-action form
/// ([`ClientPlugin::document_data`]). A card Core marked as an unbound copy
/// comes back read-only ([`ResolvedPluginView::into_read_only`]).
pub(crate) fn present_card(
    catalog: &UiCatalog,
    message: &PluginMessage,
    state: &CardState,
    presentation: &CardPresentation<'_>,
) -> Result<Value> {
    let mut view = catalog.resolve_with_state(message, state.layers(), presentation.context());
    if state.unbound {
        view = view.into_read_only();
    }
    let available = view.available;
    let mut view = serde_json::to_value(view).map_err(|_| invalid())?;
    if available
        && let Some((plugin, contribution)) =
            plugin_contribution_of(catalog, message, Some(presentation.kind))
        && let Some(object) = view.as_object_mut()
    {
        object.insert(
            "data".into(),
            plugin.document_data(contribution, &message.payload, state.layers()),
        );
    }
    Ok(view)
}

/// A card action ready to run, or the problems with its form.
pub(crate) enum PreparedAction {
    FormErrors(Vec<UiFormError>),
    Reauthenticate(Value),
    Ready {
        target: UiActionTarget,
        /// The action input: declared bindings over the merged card data, plus
        /// the validated form values and the choices selection.
        payload: Value,
        /// The card's entity (`entityPath`), for the result's `sharedState`.
        entity: Option<String>,
    },
}

pub(crate) const REAUTHENTICATION_INPUT_FIELDS: [&str; 5] = [
    "action",
    "challengeOperation",
    "completeOperation",
    "expectedRevision",
    "purpose",
];

impl PreparedAction {
    pub(crate) fn bind_target(
        target: UiActionTarget,
        action: &flare_im_plugin_sdk_protocol::ui::UiAction,
        payload: Value,
        entity: Option<String>,
    ) -> Result<Self> {
        if matches!(
            target,
            UiActionTarget::Native {
                capability: NativeCapability::Reauthenticate,
                ..
            }
        ) {
            if !REAUTHENTICATION_INPUT_FIELDS
                .iter()
                .all(|field| action.input.contains_key(*field))
            {
                return Err(invalid());
            }
            return Ok(Self::Reauthenticate(payload));
        }
        Ok(Self::Ready {
            target,
            payload,
            entity,
        })
    }
}

/// Check the action against the catalog (declaration, platform, gesture, host
/// consent: `native`, the host profile's allowlist), validate its form, read the choices selection, and bind the input,
/// all over the document's data ([`ClientPlugin::document_data`]): the merged
/// card data, or `{"config": ...}` for a composer-action form, so its inputs'
/// `maxPath` and `defaultPath` apply as the host rendered them. Nothing is
/// sent from here.
pub(crate) fn prepare_action(
    app: &str,
    catalog: &UiCatalog,
    request: &InvokeRequest,
    stored: Option<&crate::domain::IMMessage>,
    native: &BTreeSet<NativeCapability>,
) -> Result<PreparedAction> {
    let message = &request.message;
    let target = catalog
        .action(
            app,
            &message.plugin_id,
            &message.contribution_id,
            &request.action_id,
            request.platform,
            native,
            request.user_gesture,
            now_ms(),
        )
        .map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "sdk.plugin.ui_action_unavailable",
            )
        })?;
    let (plugin, contribution) =
        plugin_contribution_of(catalog, message, None).ok_or_else(invalid)?;
    let action = contribution
        .schema
        .actions
        .iter()
        .find(|a| a.id == request.action_id)
        .ok_or_else(invalid)?;
    let entity = contribution.entity_of(&message.payload);
    let mut data = plugin.document_data(
        contribution,
        &message.payload,
        CardState::of(stored, entity.as_deref()).layers(),
    );
    // Composer documents use app configuration, never arbitrary envelope
    // payload. Their navigation may also bind the conversation the host is in.
    // Take that single context field from the request, so a page workflow can
    // open without allowing the envelope to replace configuration or identity.
    if contribution.kind == UiContributionKind::ComposerAction
        && let Some(conversation) = request.conversation_id.as_deref()
        && let Some(object) = data.as_object_mut()
    {
        object.insert("conversationId".into(), Value::String(conversation.into()));
    }
    let mut extra = Map::new();
    if !action.form.is_empty() || request.form_values.is_some() {
        let values = request.form_values.as_ref().unwrap_or(&Value::Null);
        match contribution
            .schema
            .validate_form_over(action, &data, values)
        {
            Ok(values) => extra.extend(values),
            Err(errors) => return Ok(PreparedAction::FormErrors(errors)),
        }
    }
    match (
        contribution.schema.choices_for(&action.id),
        request.selection.as_deref(),
    ) {
        (Some(choices), Some(selection)) => {
            let (name, value) = choices
                .selection_input(&data, selection)
                .map_err(|_| invalid())?;
            extra.insert(name, value);
        }
        (None, None) => {}
        // A choices action needs a selection; a selection needs a choices action.
        _ => return Err(invalid()),
    }
    let payload = flare_im_plugin_sdk_protocol::ui::bind_action_input_with(action, &data, extra)
        .map_err(|_| invalid())?;
    PreparedAction::bind_target(target, action, payload, entity)
}

/// The detail of a card, ready to request page by page.
pub(crate) struct PreparedDetail {
    detail: UiDetail,
    /// The first page's input, bound over the merged card data.
    first: Value,
}
impl PreparedDetail {
    pub fn operation(&self) -> &str {
        &self.detail.operation
    }
    /// The operation input of the first page, or with `cursor` of the page
    /// after it ([`UiDetail::page_input`]): refused for a detail without
    /// `cursorPath` and for a malformed cursor.
    pub fn input(&self, cursor: Option<&str>) -> Result<Value> {
        match cursor {
            None => Ok(self.first.clone()),
            Some(cursor) => self
                .detail
                .page_input(self.first.clone(), cursor)
                .map_err(|_| invalid()),
        }
    }
}

/// The detail operation of a card and its first page's input, bound over the
/// merged card data.
pub(crate) fn prepare_detail(
    app: &str,
    catalog: &UiCatalog,
    request: &DetailRequest,
    stored: Option<&crate::domain::IMMessage>,
) -> Result<PreparedDetail> {
    let message = &request.message;
    let detail = catalog
        .detail(
            app,
            &message.plugin_id,
            &message.contribution_id,
            request.platform,
            request.user_gesture,
            now_ms(),
        )
        .map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "sdk.plugin.ui_action_unavailable",
            )
        })?;
    let contribution = contribution_of(catalog, message, Some(UiContributionKind::MessageContent))
        .ok_or_else(invalid)?;
    let data = CardState::of(stored, contribution.entity_of(&message.payload).as_deref())
        .layers()
        .merge(contribution, &message.payload);
    let first = detail.bind_input(&data).map_err(|_| invalid())?;
    Ok(PreparedDetail { detail, first })
}

/// One page of a card's detail: the detail document resolved against the
/// detail operation's data, with `nextCursor` while a paged detail has more.
pub(crate) fn detail_page(
    catalog: &UiCatalog,
    message: &PluginMessage,
    data: &Value,
    presentation: &CardPresentation<'_>,
) -> ResolvedPluginView {
    catalog.resolve_detail(message, data, presentation.context())
}

/// Entries a view shows, over all of its entries blocks: how far a refresh
/// reads to keep the pages the host had loaded.
pub(crate) fn detail_entries(view: &ResolvedPluginView) -> usize {
    view.blocks
        .iter()
        .map(|block| match block {
            ResolvedUiBlock::Entries(entries) => entries.items.len(),
            _ => 0,
        })
        .sum()
}

/// The cursor of the page a refresh reads next, while the view is short of
/// the `wanted` entries, has a next page, and fewer than
/// [`MAX_DETAIL_REFRESH_PAGES`] pages were read.
pub(crate) fn detail_refresh_continues(
    view: &ResolvedPluginView,
    wanted: usize,
    pages: usize,
) -> Option<&str> {
    (pages < MAX_DETAIL_REFRESH_PAGES && detail_entries(view) < wanted)
        .then_some(view.next_cursor.as_deref())
        .flatten()
}

/// A detail view as the bindings return it.
pub(crate) fn detail_view(view: &ResolvedPluginView) -> Result<Value> {
    serde_json::to_value(view).map_err(|_| invalid())
}
