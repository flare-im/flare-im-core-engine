use flare_im_plugin_sdk_protocol::bridge::{BridgeError, BridgeErrorCode, FlowResult, FlowStatus};
use flare_im_plugin_sdk_protocol::manifest::{ClientPlatform, FlowRef, UiContributionKind};
use flare_im_plugin_sdk_protocol::ui::{
    ClientPlugin, UiAction, UiActionContinuation, UiActionTarget, UiCatalog, UiFlowTransition,
    UiRenderContext,
};
use serde_json::{Value, json};

use super::{CapabilityApi, page::PageContinuationOrigin};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::EventBus;
use crate::runtime::extension::bundle::flows::{
    FlowCaller, FlowEntry, FlowPage, FlowSessions, conclusion, valid_value,
};
use crate::runtime::extension::host::capability_host::CapabilityHostRequests;

pub(super) struct FlowCall {
    pub caller: FlowCaller,
    pub target: FlowRef,
    pub provider: String,
    pub input: Value,
    pub platform: ClientPlatform,
    pub declared: bool,
}

impl CapabilityApi {
    pub(super) fn flow_page(
        &self,
        viewer: &str,
        plugin: &str,
        page: &str,
        conversation: Option<String>,
    ) -> FlowPage {
        FlowPage {
            app: self.default_app_id.clone(),
            viewer: viewer.to_owned(),
            plugin: plugin.to_owned(),
            page: page.to_owned(),
            conversation,
        }
    }

    pub(super) fn bind_flow_page(
        &self,
        request: &mut crate::extension::capability::ui_page::PageRequest,
        viewer: &str,
    ) -> Result<()> {
        if let Some(id) = request.flow_id.as_deref() {
            let page = self.flow_page(
                viewer,
                &request.plugin_id,
                &request.page,
                request.conversation_id.clone(),
            );
            let arguments = self
                .flows
                .entry_arguments(id, &page)
                .ok_or_else(|| flow_error(BridgeError::new(BridgeErrorCode::PermissionDenied)))?;
            request.arguments = Some(Value::Object(arguments));
        }
        Ok(())
    }

    pub(super) async fn invoke_flow_action(
        &self,
        request: &crate::extension::capability::ui_page::PageActionRequest,
        action: &UiAction,
        target: UiActionTarget,
        payload: Value,
        viewer: &str,
    ) -> Result<Value> {
        if !self.supports_flows() {
            return Err(flow_error(BridgeError::new(BridgeErrorCode::Unavailable)));
        }
        let page = self.flow_page(
            viewer,
            &request.page.plugin_id,
            &request.page.page,
            request.conversation_id.clone(),
        );
        match target {
            UiActionTarget::Flow {
                plugin_id,
                flow,
                input,
            } => {
                let provider = plugin_id.clone().unwrap_or_else(|| page.plugin.clone());
                let call = FlowCall {
                    caller: FlowCaller {
                        page,
                        parent: request.flow_id.clone(),
                        bundle_session: None,
                        recovery_key: None,
                        locale: request.locale.clone(),
                    },
                    target: FlowRef { plugin_id, flow },
                    provider,
                    input: bound_value(input, payload)?,
                    platform: request.platform,
                    declared: true,
                };
                self.run_declared_flow(
                    call,
                    match action.continuation.as_ref() {
                        Some(UiActionContinuation::Page(page)) => Some(page),
                        _ => None,
                    },
                )
                .await
            }
            UiActionTarget::Complete { output } => {
                let id = request.flow_id.as_deref().ok_or_else(|| {
                    flow_error(BridgeError::new(BridgeErrorCode::PermissionDenied))
                })?;
                let output = bound_value(output, payload)?;
                let result = self
                    .flows
                    .complete(id, &page, None, (!output.is_null()).then_some(output))
                    .map_err(flow_error)?;
                Ok(json!({"kind":"flowComplete", "result":result}))
            }
            _ => Err(invalid()),
        }
    }
    pub(super) fn supports_flows(&self) -> bool {
        self.plugin_host
            .profile()
            .is_some_and(|p| p.flow_modal_stack)
    }

    pub(super) async fn run_flow(
        &self,
        call: FlowCall,
    ) -> std::result::Result<FlowResult, BridgeError> {
        if !self.supports_flows() {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        let bus = self
            .bus
            .as_ref()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?;
        let (_, catalog) = self
            .fetch_plugin_ui_catalog()
            .await
            .map_err(|_| BridgeError::new(BridgeErrorCode::Unavailable))?;
        let entry = resolve_entry(&catalog, &call)?;
        let id = uuid::Uuid::new_v4().to_string();
        let page = call.caller.page.clone();
        let tracked = call.caller.recovery_key.clone();
        let caller_session = call.caller.bundle_session.clone();
        let request = json!({
            "flowId": id, "pluginId": entry.page.plugin, "page": entry.page.page,
            "arguments": {"flowId": id, "input": entry.input},
            "locale": call.caller.locale, "conversationId": page.conversation,
            "parentFlowId": call.caller.parent,
        });
        let Some(mut answer) = self.flows.begin(&id, call.caller, entry) else {
            return Ok(conclusion(FlowStatus::Failed));
        };
        let requests = &self.plugin_host.capability_host.requests;
        let mut running = RunningFlow {
            flows: &self.flows,
            requests,
            bus,
            id: &id,
            opened: false,
        };
        if let (Some(records), Some(key)) = (&self.flow_records, tracked.as_deref()) {
            records
                .save(&page.app, &page.viewer, &id, key)
                .await
                .map_err(|_| BridgeError::new(BridgeErrorCode::Unavailable))?;
        }
        let result = self.session_guard.run(async {
            self.session_guard.ensure_unchanged(Some(&page.viewer)).await?;
            self.require_bundle_device_session(caller_session.as_deref())?;
            if let Ok(result) = answer.try_recv() {
                return Ok(result);
            }
            running.opened = true;
            let result = tokio::select! {
                biased;
                result = answer => result.unwrap_or_else(|_| conclusion(FlowStatus::Cancelled)),
                host = requests.ask(bus, "openFlow", request) => {
                    if host.is_none() || host.is_some_and(|reply| reply.0["cancelled"] == true) {
                        conclusion(FlowStatus::Cancelled)
                    } else {
                        conclusion(FlowStatus::Failed)
                    }
                }
            };
            Ok(result)
        }).await;
        if let Ok(result) = &result {
            self.flows.finish(&id, result.clone());
        }
        drop(running);
        if let (Some(records), Some(_)) = (&self.flow_records, tracked)
            && let Err(error) = records.remove(&page.app, &page.viewer, &id).await
        {
            tracing::warn!(code = ?error.code(), "plugin flow recovery cleanup failed");
        }
        result.map_err(|_| BridgeError::new(BridgeErrorCode::Revoked))
    }

    pub(super) async fn continue_through_flow(
        &self,
        origin: &PageContinuationOrigin,
        viewer: &str,
        transition: &UiFlowTransition,
        operation_data: &Value,
    ) -> Result<Value> {
        let page = self.flow_page(
            viewer,
            &origin.plugin_id,
            &origin.page,
            origin.conversation_id.clone(),
        );
        let target = transition.flow_ref();
        let provider = target
            .plugin_id
            .clone()
            .unwrap_or_else(|| origin.plugin_id.clone());
        let result = self
            .run_flow(FlowCall {
                caller: FlowCaller {
                    page,
                    parent: origin.flow_id.clone(),
                    bundle_session: None,
                    recovery_key: None,
                    locale: origin.locale.clone(),
                },
                target,
                provider,
                input: transition
                    .bind_input(operation_data)
                    .map_err(|_| invalid())?,
                platform: origin.platform,
                declared: true,
            })
            .await
            .map_err(flow_error)?;
        let next = transition
            .resolve_next(operation_data, &result)
            .map_err(|_| invalid())?;
        let mut outcome = json!({"kind": "flow", "result": result});
        if let Some(mut next) = next {
            let plugin = next["target"]["pluginId"]
                .as_str()
                .unwrap_or(&origin.plugin_id);
            let page = next["target"]["page"].as_str().unwrap_or_default();
            let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
            let context = UiRenderContext {
                app: &self.default_app_id,
                platform: origin.platform,
                kind: UiContributionKind::Page,
                viewer,
                locale: &origin.locale,
                now_ms: crate::extension::capability::ui_page::now_ms(),
            };
            if catalog.page(plugin, page, &context).is_ok() {
                next["target"]["pluginId"] = Value::String(plugin.to_owned());
                outcome["next"] = crate::extension::capability::ui_page::page_navigation(
                    next,
                    origin.conversation_id.as_deref(),
                );
            }
        }
        Ok(outcome)
    }

    pub(super) async fn run_declared_flow(
        &self,
        call: FlowCall,
        transition: Option<&flare_im_plugin_sdk_protocol::ui::UiPageTransition>,
    ) -> Result<Value> {
        let conversation = call.caller.page.conversation.clone();
        let result = self.run_flow(call).await.map_err(flow_error)?;
        let data = serde_json::to_value(result)
            .map_err(|_| CoreSdkError::system("plugin flow result encoding"))?;
        let mut outcome = json!({"kind":"flow", "result":data});
        if let Some(transition) = transition.filter(|t| t.action_id.is_none() && t.run.is_none())
            && let Ok(Some(next)) = transition.resolve(&data)
        {
            outcome["next"] = crate::extension::capability::ui_page::page_navigation(
                next,
                conversation.as_deref(),
            );
        }
        Ok(outcome)
    }
}

pub(super) fn bound_value(literal: Option<Value>, payload: Value) -> Result<Value> {
    let Some(mut value) = literal else {
        return Ok(if payload.as_object().is_some_and(|p| p.is_empty()) {
            Value::Null
        } else {
            payload
        });
    };
    if let Value::Object(mut input) = payload
        && !input.is_empty()
    {
        let target = value.as_object_mut().ok_or_else(invalid)?;
        if input.keys().any(|name| target.contains_key(name)) {
            return Err(invalid());
        }
        target.append(&mut input);
    }
    Ok(value)
}

struct RunningFlow<'a> {
    flows: &'a FlowSessions,
    requests: &'a CapabilityHostRequests,
    bus: &'a EventBus,
    id: &'a str,
    opened: bool,
}

impl Drop for RunningFlow<'_> {
    fn drop(&mut self) {
        self.flows
            .finish(self.id, conclusion(FlowStatus::Cancelled));
        if self.opened {
            self.requests
                .notify(self.bus, "closeFlow", json!({"flowId": self.id}));
        }
    }
}

fn resolve_entry(
    catalog: &UiCatalog,
    call: &FlowCall,
) -> std::result::Result<FlowEntry, BridgeError> {
    let missing = || BridgeError::new(BridgeErrorCode::NotFound);
    let caller = &call.caller.page;
    let source = catalog
        .plugins
        .iter()
        .find(|p| p.plugin_id == caller.plugin)
        .ok_or_else(missing)?;
    let provider_id = if call.declared {
        resolve_flow_provider(source, &call.provider).ok_or_else(missing)?
    } else {
        &call.provider
    };
    if !allows_target(source, call, provider_id) {
        return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
    }
    let provider = catalog
        .plugins
        .iter()
        .find(|p| p.plugin_id == provider_id)
        .ok_or_else(missing)?;
    let id = format!("{}.{}", provider.plugin_id, call.target.flow);
    let flow = provider
        .extensions
        .contributions
        .iter()
        .find(|c| c.kind == UiContributionKind::Flow && c.id == id && c.upgrade.is_none())
        .ok_or_else(missing)?;
    let page = flow.entry.as_deref().ok_or_else(missing)?;
    catalog
        .page(
            &provider.plugin_id,
            page,
            &UiRenderContext {
                app: &caller.app,
                platform: call.platform,
                kind: UiContributionKind::Page,
                viewer: &caller.viewer,
                locale: &call.caller.locale,
                now_ms: crate::extension::capability::ui_page::now_ms(),
            },
        )
        .map_err(|_| missing())?;
    if !flow
        .input_schema
        .as_ref()
        .is_some_and(|schema| valid_value(schema, &call.input))
    {
        return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
    }
    Ok(FlowEntry {
        page: FlowPage {
            plugin: provider.plugin_id.clone(),
            page: page.to_owned(),
            ..caller.clone()
        },
        provider_version: provider.version.clone(),
        flow: id,
        platform: call.platform,
        input: call.input.clone(),
        output_schema: flow.output_schema.clone().ok_or_else(missing)?,
    })
}

fn resolve_flow_provider<'a>(plugin: &'a ClientPlugin, reference: &'a str) -> Option<&'a str> {
    match reference.strip_prefix('@') {
        Some(alias) => plugin.dependency_aliases.get(alias).map(String::as_str),
        None => Some(reference),
    }
}

fn allows_target(source: &ClientPlugin, call: &FlowCall, provider_id: &str) -> bool {
    source.flow_targets.iter().any(|target| {
        let provider = target.plugin_id.as_deref().unwrap_or(&source.plugin_id);
        (call.declared || *target == call.target)
            && target.flow == call.target.flow
            && resolve_flow_provider(source, provider) == Some(provider_id)
    })
}

pub(super) fn flow_error(error: BridgeError) -> CoreSdkError {
    match error.code {
        BridgeErrorCode::PermissionDenied => {
            CoreSdkError::localized(ErrorCode::PermissionDenied, "sdk.plugin.flow_denied")
        }
        BridgeErrorCode::InvalidParams => invalid(),
        _ => CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            "sdk.plugin.flow_unavailable",
        ),
    }
}

fn invalid() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.plugin.invalid_flow_input")
}
