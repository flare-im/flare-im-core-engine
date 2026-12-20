use flare_im_plugin_sdk_protocol::bridge::{
    BridgeError, BridgeErrorCode, HostCapabilityParams, ReauthenticateParams, SealedRunParams,
};
use flare_im_plugin_sdk_protocol::manifest::{ClientPlatform, SealedField, SealedKind};
use flare_im_plugin_sdk_protocol::ui::{ClientPlugin, NativeCapability, UiActionTarget, UiCatalog};
use serde::Serialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{CapabilityApi, CapabilityDispatchResult, HttpApiResponse};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::bundle::broker::{SessionContext, bridge_error_of};
use crate::runtime::extension::host::capability_host::{HostReply, ProtectedRead};

const MAX_SENSITIVE_REQUEST_BYTES: usize = 128 * 1024;
const MAX_SEALED_SECRET_BYTES: usize = 4096;

type BridgeResult<T> = std::result::Result<T, BridgeError>;

fn allows_transient(plugin: &ClientPlugin, operation: &str) -> bool {
    crate::domain::config::model::defaults::is_under_namespace(operation, &plugin.plugin_id)
        && plugin.operations.contains(operation)
        && plugin.transient_operations.contains(operation)
        && !plugin.query_operations.contains(operation)
}

pub(super) struct SensitiveCall<'a> {
    pub plugin_id: &'a str,
    pub operation: &'a str,
    pub viewer: &'a str,
    pub conversation: Option<&'a str>,
    pub message: Option<&'a str>,
}

impl<'a> SensitiveCall<'a> {
    fn bundle(context: &'a SessionContext, operation: &'a str) -> Self {
        Self {
            plugin_id: &context.plugin_id,
            operation,
            viewer: &context.viewer,
            conversation: context.conversation_id.as_deref(),
            message: context.message_id.as_deref(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct DeclaredReauthentication<'a> {
    pub plugin_id: &'a str,
    pub contribution_id: &'a str,
    pub action_id: &'a str,
    pub platform: ClientPlatform,
    pub locale: &'a str,
    pub viewer: Option<&'a str>,
    pub conversation: Option<&'a str>,
    pub message: Option<&'a str>,
}

enum ReauthenticationOrigin<'a> {
    Bundle {
        session_id: &'a str,
        context: &'a SessionContext,
    },
    Declared(DeclaredReauthentication<'a>),
}

struct ReauthenticationScope<'a> {
    plugin_id: &'a str,
    version: &'a str,
    viewer: &'a str,
    locale: &'a str,
    conversation: Option<&'a str>,
    message: Option<&'a str>,
    origin: ReauthenticationOrigin<'a>,
}

impl ReauthenticationScope<'_> {
    fn session_id(&self) -> Option<&str> {
        match self.origin {
            ReauthenticationOrigin::Bundle { session_id, .. } => Some(session_id),
            ReauthenticationOrigin::Declared(_) => None,
        }
    }

    fn call<'a>(&'a self, operation: &'a str) -> SensitiveCall<'a> {
        SensitiveCall {
            operation,
            plugin_id: self.plugin_id,
            viewer: self.viewer,
            conversation: self.conversation,
            message: self.message,
        }
    }
}

fn reauthentication_denied() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::PermissionDenied,
        "sdk.plugin.native_action_unavailable",
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SensitiveRequest<'a> {
    capability_id: &'a str,
    payload: &'a Value,
    conversation_id: Option<&'a str>,
    request_id: &'a str,
    expected_app_id: &'a str,
    expected_user_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_id: Option<&'a str>,
}

impl CapabilityApi {
    async fn dispatch_sensitive(
        &self,
        call: SensitiveCall<'_>,
        payload: HostReply,
    ) -> Result<CapabilityDispatchResult> {
        let http = self
            .http
            .as_ref()
            .ok_or_else(|| CoreSdkError::system("sensitive HTTP transport unavailable"))?;
        self.session_guard
            .run(async {
                self.session_guard
                    .ensure_unchanged(Some(call.viewer))
                    .await?;
                let request_id = uuid::Uuid::new_v4().to_string();
                let request = SensitiveRequest {
                    capability_id: call.operation,
                    payload: &payload.0,
                    conversation_id: call.conversation,
                    request_id: &request_id,
                    expected_app_id: &self.default_app_id,
                    expected_user_id: call.viewer,
                    message_id: call.message,
                };
                // A fixed allocation avoids leaving an unwiped buffer behind on growth.
                let mut body = Zeroizing::new(vec![0_u8; MAX_SENSITIVE_REQUEST_BYTES]);
                let mut writer = body.as_mut_slice();
                serde_json::to_writer(&mut writer, &request)
                    .map_err(|_| CoreSdkError::system("invalid sensitive capability input"))?;
                let length = MAX_SENSITIVE_REQUEST_BYTES - writer.len();
                body.truncate(length);
                drop(payload);
                let reply: HttpApiResponse<
                    crate::infrastructure::protocol::wire::capability::HttpCapabilityReply,
                > = http
                    .post_sensitive_json("/api/v1/capabilities/dispatch", body)
                    .await?;
                let Some(reply) = reply.data.filter(|_| reply.code == 0) else {
                    return Err(CoreSdkError::system("sensitive capability outcome unknown"));
                };
                let reply = CapabilityDispatchResult::from(reply);
                if reply.request_id != request_id
                    || reply.plugin_id != call.plugin_id
                    || reply.capability_id != call.operation
                {
                    return Err(CoreSdkError::system(
                        "sensitive capability response identity mismatch",
                    ));
                }
                Ok(reply)
            })
            .await
    }

    pub(super) async fn run_sealed_command(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: SealedRunParams,
        sealed: SealedField,
        locale: &str,
    ) -> BridgeResult<Value> {
        let call = SensitiveCall::bundle(context, &params.operation);
        let response = self
            .run_sealed(
                call,
                &context.plugin_version,
                Some(session_id),
                Some(context),
                &sealed,
                locale,
                params.input,
                &params.command_id,
            )
            .await?;
        super::plugin_bundle::operation_result(Ok(response), Some(params.command_id))
    }

    pub(super) async fn run_declared_sealed(
        &self,
        call: SensitiveCall<'_>,
        version: &str,
        sealed: &SealedField,
        locale: &str,
        input: Value,
        command_id: &str,
    ) -> BridgeResult<CapabilityDispatchResult> {
        let Value::Object(input) = input else {
            return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
        };
        self.run_sealed(call, version, None, None, sealed, locale, input, command_id)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_sealed(
        &self,
        call: SensitiveCall<'_>,
        version: &str,
        session_id: Option<&str>,
        bundle_context: Option<&SessionContext>,
        sealed: &SealedField,
        locale: &str,
        mut payload: serde_json::Map<String, Value>,
        command_id: &str,
    ) -> BridgeResult<CapabilityDispatchResult> {
        if matches!(sealed.field.as_str(), "commandId" | "command_id")
            || payload.contains_key(&sealed.field)
            || payload.contains_key("commandId")
            || payload.contains_key("command_id")
        {
            return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
        }
        self.check_sealed_host(sealed.kind)?;
        self.ensure_sensitive_owner(call.viewer, session_id).await?;
        self.check_sealed_command(&call, version, bundle_context, sealed)
            .await?;
        let mut secret = self
            .collect_sealed(
                &call,
                session_id,
                sealed.kind,
                sealed.localized_prompt(locale),
            )
            .await?;
        self.check_sealed_host(sealed.kind)?;
        self.check_sealed_command(&call, version, bundle_context, sealed)
            .await?;
        self.ensure_sensitive_owner(call.viewer, session_id).await?;
        payload.insert("commandId".into(), Value::String(command_id.to_owned()));
        payload.insert(sealed.field.clone(), secret.0.take());
        self.dispatch_sensitive(call, HostReply(Value::Object(payload)))
            .await
            .map_err(outcome_unknown)
    }

    async fn collect_sealed(
        &self,
        call: &SensitiveCall<'_>,
        session_id: Option<&str>,
        kind: SealedKind,
        prompt: &str,
    ) -> BridgeResult<HostReply> {
        let secret = self
            .ask_sensitive_host(
                call.viewer,
                session_id,
                "collectSealed",
                json!({
                    "pluginId": call.plugin_id, "kind": kind, "prompt": prompt,
                }),
                "secret",
                None,
            )
            .await?;
        if secret.0.as_str().is_none_or(|text| {
            text.is_empty()
                || text.len() > MAX_SEALED_SECRET_BYTES
                || (kind == SealedKind::Pin && !text.bytes().all(|byte| byte.is_ascii_digit()))
        }) {
            return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
        }
        Ok(secret)
    }

    fn check_sealed_host(&self, kind: SealedKind) -> BridgeResult<()> {
        if !self.supports_sealed(kind) || self.http.is_none() {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        if !self.link_is_online() {
            return Err(BridgeError::new(BridgeErrorCode::Offline));
        }
        Ok(())
    }

    pub(super) fn link_is_online(&self) -> bool {
        self.link_status
            .as_ref()
            .is_some_and(|status| status.load().phase == crate::events::ConnectionPhase::Online)
    }

    fn supports_sealed(&self, kind: SealedKind) -> bool {
        self.plugin_host
            .profile()
            .is_some_and(|profile| profile.sealed_kinds.contains(&kind))
    }

    async fn check_sealed_command(
        &self,
        call: &SensitiveCall<'_>,
        version: &str,
        bundle_context: Option<&SessionContext>,
        sealed: &SealedField,
    ) -> BridgeResult<()> {
        let (_, catalog) = self
            .fetch_plugin_ui_catalog()
            .await
            .map_err(|error| bridge_error_of(&error))?;
        if let Some(context) = bundle_context
            && !bundle_matches_catalog(&catalog, context)
        {
            return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
        }
        check_plugin(&catalog, call.plugin_id, version, |plugin| {
            crate::domain::config::model::defaults::is_under_namespace(
                call.operation,
                &plugin.plugin_id,
            ) && plugin.operations.contains(call.operation)
                && !plugin.transient_operations.contains(call.operation)
                && !plugin.query_operations.contains(call.operation)
                && plugin.sealed_operations.get(call.operation) == Some(sealed)
        })
    }

    pub(super) async fn run_bundle_reauthentication(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: ReauthenticateParams,
    ) -> BridgeResult<Value> {
        let locale = self
            .plugin_host
            .bundles
            .sessions
            .with(session_id, |session| session.hello().locale.clone())
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::Revoked))?;
        let scope = ReauthenticationScope {
            plugin_id: &context.plugin_id,
            version: &context.plugin_version,
            viewer: &context.viewer,
            locale: &locale,
            conversation: context.conversation_id.as_deref(),
            message: context.message_id.as_deref(),
            origin: ReauthenticationOrigin::Bundle {
                session_id,
                context,
            },
        };
        let response = self
            .run_reauthentication(scope, params, HostReply(json!({})))
            .await?;
        super::plugin_bundle::operation_result(Ok(response), None)
    }

    pub(super) async fn run_declared_reauthentication(
        &self,
        catalog: &UiCatalog,
        action: DeclaredReauthentication<'_>,
        mut completion: HostReply,
    ) -> Result<Value> {
        if has_command_id(&completion.0) {
            return Err(crate::extension::capability::ui::invalid());
        }
        let fields = completion
            .0
            .as_object_mut()
            .ok_or_else(crate::extension::capability::ui::invalid)?;
        let params = HostCapabilityParams {
            name: NativeCapability::Reauthenticate,
            params: Some(Value::Object(
                crate::extension::capability::ui::REAUTHENTICATION_INPUT_FIELDS
                    .into_iter()
                    .filter_map(|key| fields.remove(key).map(|value| (key.into(), value)))
                    .collect(),
            )),
        }
        .reauthenticate()
        .ok_or_else(crate::extension::capability::ui::invalid)?;
        let viewer = action.viewer.ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::NotConnected, "sdk.capability.session_required")
        })?;
        let version = catalog
            .plugins
            .iter()
            .find(|plugin| plugin.plugin_id == action.plugin_id)
            .map(|plugin| plugin.version.as_str())
            .ok_or_else(reauthentication_denied)?;
        let scope = ReauthenticationScope {
            plugin_id: action.plugin_id,
            version,
            viewer,
            locale: action.locale,
            conversation: action.conversation,
            message: action.message,
            origin: ReauthenticationOrigin::Declared(action),
        };
        match self.run_reauthentication(scope, params, completion).await {
            Ok(response) => Ok(super::presentation::operation_outcome(&response)),
            Err(error) => match error.code {
                BridgeErrorCode::Cancelled => Ok(json!({"kind": "cancelled"})),
                BridgeErrorCode::Unavailable => Ok(json!({"kind": "unavailable"})),
                BridgeErrorCode::Revoked => Err(CoreSdkError::localized(
                    ErrorCode::NotConnected,
                    "sdk.plugin_command.session_changed",
                )),
                BridgeErrorCode::InvalidParams => Err(crate::extension::capability::ui::invalid()),
                BridgeErrorCode::OutcomeUnknown => Err(CoreSdkError::localized(
                    ErrorCode::OperationTimeout,
                    "sdk.plugin.outcome_unknown",
                )),
                _ => Err(reauthentication_denied()),
            },
        }
    }

    async fn run_reauthentication(
        &self,
        scope: ReauthenticationScope<'_>,
        params: ReauthenticateParams,
        mut completion: HostReply,
    ) -> BridgeResult<CapabilityDispatchResult> {
        if self.bus.is_none() || self.http.is_none() {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        let session_id = scope.session_id();
        let sealed = self.check_reauthentication(&scope, &params).await?;
        if let Some(sealed) = &sealed {
            self.check_sealed_host(sealed.kind)?;
        }
        self.ensure_sensitive_owner(scope.viewer, session_id)
            .await?;
        let challenge = self
            .dispatch_sensitive(
                scope.call(&params.challenge_operation),
                HostReply(json!({"action": params.action})),
            )
            .await
            .map_err(outcome_unknown)?;
        if !challenge.success {
            return Ok(challenge);
        }
        let mut answer = self.ask_sensitive_host(scope.viewer, session_id, "reauthenticate", json!({
            "pluginId": scope.plugin_id, "action": params.action, "purpose": params.purpose,
            "challengeOperation": params.challenge_operation, "completeOperation": params.complete_operation,
            "expectedRevision": params.expected_revision, "challenge": challenge.data,
        }), "completion", None).await?;
        if has_command_id(&answer.0) {
            return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
        }
        let fields = answer
            .0
            .as_object_mut()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
        let bound = completion
            .0
            .as_object_mut()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
        if fields.get("expectedRevision").and_then(Value::as_str) != Some(&params.expected_revision)
            || fields.keys().any(|key| bound.contains_key(key))
        {
            return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
        }
        bound.append(fields);
        if self.check_reauthentication(&scope, &params).await? != sealed {
            return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
        }
        let call = scope.call(&params.complete_operation);
        if let Some(policy) = &sealed {
            self.fill_reauthentication_seal(&scope, &call, policy, bound)
                .await?;
            if self.check_reauthentication(&scope, &params).await? != sealed {
                return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
            }
        }
        self.ensure_sensitive_owner(scope.viewer, session_id)
            .await?;
        self.dispatch_sensitive(call, completion)
            .await
            .map_err(outcome_unknown)
    }

    async fn fill_reauthentication_seal(
        &self,
        scope: &ReauthenticationScope<'_>,
        call: &SensitiveCall<'_>,
        sealed: &SealedField,
        bound: &mut serde_json::Map<String, Value>,
    ) -> BridgeResult<()> {
        let confirmation = sealed.confirmation.as_ref();
        if bound.contains_key(&sealed.field)
            || confirmation.is_some_and(|field| bound.contains_key(&field.field))
        {
            return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
        }
        self.check_sealed_host(sealed.kind)?;
        let mut secret = self
            .collect_sealed(
                call,
                scope.session_id(),
                sealed.kind,
                sealed.localized_prompt(scope.locale),
            )
            .await?;
        if let Some(field) = confirmation {
            let mut answer = self
                .collect_sealed(
                    call,
                    scope.session_id(),
                    sealed.kind,
                    field.localized_prompt(scope.locale),
                )
                .await?;
            if answer.0 != secret.0 {
                return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
            }
            bound.insert(field.field.clone(), answer.0.take());
        }
        bound.insert(sealed.field.clone(), secret.0.take());
        Ok(())
    }

    async fn check_reauthentication(
        &self,
        scope: &ReauthenticationScope<'_>,
        params: &ReauthenticateParams,
    ) -> BridgeResult<Option<SealedField>> {
        let native = self.plugin_client().native;
        if !native.contains(&NativeCapability::Reauthenticate) {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        let (_, catalog) = self
            .fetch_plugin_ui_catalog()
            .await
            .map_err(|error| bridge_error_of(&error))?;
        let plugin = catalog
            .plugins
            .iter()
            .find(|plugin| {
                plugin.plugin_id == scope.plugin_id
                    && plugin.version == scope.version
                    && plugin
                        .extensions
                        .native_capabilities
                        .contains(&NativeCapability::Reauthenticate)
                    && allows_transient(plugin, &params.challenge_operation)
                    && !plugin
                        .sealed_operations
                        .contains_key(&params.challenge_operation)
                    && allows_transient(plugin, &params.complete_operation)
            })
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::PermissionDenied))?;
        match scope.origin {
            ReauthenticationOrigin::Bundle { context, .. } => {
                if !bundle_matches_catalog(&catalog, context) {
                    return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
                }
            }
            ReauthenticationOrigin::Declared(action) => {
                let target = catalog.action(
                    &self.default_app_id,
                    scope.plugin_id,
                    action.contribution_id,
                    action.action_id,
                    action.platform,
                    &native,
                    true,
                    crate::extension::capability::ui_page::now_ms(),
                );
                if !matches!(
                    target,
                    Ok(UiActionTarget::Native {
                        capability: NativeCapability::Reauthenticate,
                        ..
                    })
                ) {
                    return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
                }
            }
        }
        Ok(plugin
            .sealed_operations
            .get(&params.complete_operation)
            .cloned())
    }

    pub(super) async fn open_protected_viewer(
        &self,
        context: &SessionContext,
        session_id: &str,
        params: flare_im_plugin_sdk_protocol::bridge::UiViewProtectedParams,
    ) -> BridgeResult<Value> {
        if !self
            .plugin_host
            .profile()
            .is_some_and(|profile| profile.protected_viewer)
        {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        let image = self
            .session_guard
            .run(self.read_protected_slot(context, session_id, &params.file_id, &params.upload))
            .await
            .map_err(|error| {
                crate::extension::capability::bundle::broker::bridge_error_of(&error)
            })?;
        let opened = self
            .ask_sensitive_host(
                &context.viewer,
                Some(session_id),
                "viewProtected",
                json!({
                    "pluginId": context.plugin_id, "fileId": params.file_id,
                }),
                "opened",
                Some(ProtectedRead {
                    session_id: session_id.to_owned(),
                    context: context.clone(),
                    image: std::sync::Arc::new(image),
                }),
            )
            .await?;
        if opened.0 != Value::Bool(true) {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        Ok(Value::Null)
    }

    async fn ensure_sensitive_owner(
        &self,
        viewer: &str,
        session_id: Option<&str>,
    ) -> BridgeResult<()> {
        self.require_bundle_device_session(session_id)
            .map_err(|_| BridgeError::new(BridgeErrorCode::Revoked))?;
        self.session_guard
            .ensure_unchanged(Some(viewer))
            .await
            .map_err(|_| BridgeError::new(BridgeErrorCode::Revoked))
    }

    async fn ask_sensitive_host(
        &self,
        viewer: &str,
        session_id: Option<&str>,
        method: &str,
        request: Value,
        key: &str,
        protected_read: Option<ProtectedRead>,
    ) -> BridgeResult<HostReply> {
        self.ensure_sensitive_owner(viewer, session_id).await?;
        let bus = self
            .bus
            .as_ref()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?;
        let reply = self
            .session_guard
            .run(async {
                Ok(self
                    .plugin_host
                    .capability_host
                    .requests
                    .ask_scoped(bus, method, request, protected_read)
                    .await)
            })
            .await
            .map_err(|_| BridgeError::new(BridgeErrorCode::Revoked))?;
        self.ensure_sensitive_owner(viewer, session_id).await?;
        let mut reply = reply.ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?;
        if reply.0["cancelled"] == Value::Bool(true) {
            return Err(BridgeError::new(BridgeErrorCode::Cancelled));
        }
        if reply.0["unavailable"] == Value::Bool(true) {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        if let Some(fields) = reply.0.as_object_mut()
            && fields.len() == 1
            && let Some(value) = fields.remove(key)
        {
            return Ok(HostReply(value));
        }
        Err(BridgeError::new(BridgeErrorCode::Unavailable))
    }
}

fn bundle_matches_catalog(catalog: &UiCatalog, context: &SessionContext) -> bool {
    let Some((plugin, _, entry)) = crate::runtime::extension::bundle::offered_entry(
        catalog,
        &context.plugin_id,
        &context.contribution_id,
    ) else {
        return false;
    };
    catalog.app_id == context.app_id
        && plugin.version == context.plugin_version
        && entry.id == context.bundle_id
        && entry.sha256 == context.sha256
}

fn check_plugin(
    catalog: &UiCatalog,
    plugin_id: &str,
    version: &str,
    permitted: impl FnOnce(&ClientPlugin) -> bool,
) -> BridgeResult<()> {
    if catalog
        .plugins
        .iter()
        .find(|plugin| plugin.plugin_id == plugin_id && plugin.version == version)
        .is_some_and(permitted)
    {
        Ok(())
    } else {
        Err(BridgeError::new(BridgeErrorCode::PermissionDenied))
    }
}

pub(super) fn declared_sealed_error(error: BridgeError, command_id: &str) -> Result<Value> {
    match error.code {
        BridgeErrorCode::Cancelled => Ok(json!({"kind": "cancelled"})),
        BridgeErrorCode::Unavailable => Ok(json!({"kind": "unavailable"})),
        BridgeErrorCode::Offline => Err(CoreSdkError::localized(
            ErrorCode::NotConnected,
            "sdk.plugin.offline",
        )),
        BridgeErrorCode::OutcomeUnknown => Ok(json!({
            "kind": "outcome_unknown", "commandId": command_id,
        })),
        BridgeErrorCode::InvalidParams => Err(crate::extension::capability::ui::invalid()),
        BridgeErrorCode::Revoked => Err(CoreSdkError::localized(
            ErrorCode::NotConnected,
            "sdk.plugin_command.session_changed",
        )),
        _ => Err(CoreSdkError::localized(
            ErrorCode::PermissionDenied,
            "sdk.plugin.ui_action_unavailable",
        )),
    }
}

fn outcome_unknown(_: CoreSdkError) -> BridgeError {
    BridgeError::new(BridgeErrorCode::OutcomeUnknown)
}

fn has_command_id(value: &Value) -> bool {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(object) => {
                if object
                    .keys()
                    .any(|key| matches!(key.as_str(), "commandId" | "command_id"))
                {
                    return true;
                }
                pending.extend(object.values());
            }
            Value::Array(values) => pending.extend(values),
            _ => {}
        }
    }
    false
}
