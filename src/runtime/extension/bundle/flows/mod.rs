use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::BundleBridge;
use flare_im_plugin_sdk_protocol::bridge::{BridgeError, BridgeErrorCode, FlowResult, FlowStatus};
use flare_im_plugin_sdk_protocol::manifest::{ClientPlatform, UiContributionKind};
use flare_im_plugin_sdk_protocol::ui::UiCatalog;
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;

mod records;
pub(crate) use records::{FlowRecords, recovery_key};

const MAX_DEPTH: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowPage {
    pub app: String,
    pub viewer: String,
    pub plugin: String,
    pub page: String,
    pub conversation: Option<String>,
}

impl From<&crate::extension::capability::bundle::broker::SessionContext> for FlowPage {
    fn from(context: &crate::extension::capability::bundle::broker::SessionContext) -> Self {
        Self {
            app: context.app_id.clone(),
            viewer: context.viewer.clone(),
            plugin: context.plugin_id.clone(),
            page: context.contribution_id.clone(),
            conversation: context.conversation_id.clone(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct FlowEntry {
    pub page: FlowPage,
    pub provider_version: String,
    pub flow: String,
    pub platform: ClientPlatform,
    pub input: Value,
    pub output_schema: Value,
}

pub(crate) struct FlowCaller {
    pub page: FlowPage,
    pub parent: Option<String>,
    pub bundle_session: Option<String>,
    pub recovery_key: Option<String>,
    pub locale: String,
}

struct Active {
    caller: FlowCaller,
    entry: FlowEntry,
    bundle_session: Option<String>,
    answer: oneshot::Sender<FlowResult>,
}

#[derive(Clone, Default)]
pub(crate) struct FlowSessions(Arc<Mutex<BTreeMap<String, Active>>>);

pub(crate) fn conclusion(status: FlowStatus) -> FlowResult {
    FlowResult {
        status,
        output: None,
    }
}

pub(crate) fn valid_value(schema: &Value, value: &Value) -> bool {
    jsonschema::options()
        .with_pattern_options(jsonschema::PatternOptions::fancy_regex().size_limit(262_144))
        .build(schema)
        .is_ok_and(|validator| validator.is_valid(value))
}

impl FlowSessions {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Active>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn begin(
        &self,
        id: &str,
        caller: FlowCaller,
        entry: FlowEntry,
    ) -> Option<oneshot::Receiver<FlowResult>> {
        let mut flows = self.lock();
        let mut parent = caller.parent.as_deref();
        let mut depth = 1;
        while let Some(id) = parent {
            let flow = flows.get(id)?;
            if depth == MAX_DEPTH
                || flow.entry.flow == entry.flow
                || (depth == 1
                    && (flow.entry.page != caller.page
                        || flow.bundle_session != caller.bundle_session))
            {
                return None;
            }
            parent = flow.caller.parent.as_deref();
            depth += 1;
        }
        let (answer, receiver) = oneshot::channel();
        flows.insert(
            id.to_owned(),
            Active {
                caller,
                entry,
                bundle_session: None,
                answer,
            },
        );
        Some(receiver)
    }

    pub fn entry_arguments(&self, id: &str, page: &FlowPage) -> Option<Map<String, Value>> {
        let flows = self.lock();
        let flow = flows.get(id)?;
        if flow.entry.page != *page {
            return None;
        }
        Some(
            [
                ("flowId".into(), json!(id)),
                ("input".into(), flow.entry.input.clone()),
            ]
            .into_iter()
            .collect(),
        )
    }

    pub fn bind_bundle(&self, id: &str, page: &FlowPage, session: &str) -> bool {
        let mut flows = self.lock();
        let Some(flow) = flows.get_mut(id) else {
            return false;
        };
        if flow.entry.page != *page || flow.bundle_session.is_some() {
            return false;
        }
        flow.bundle_session = Some(session.to_owned());
        true
    }

    pub fn complete(
        &self,
        id: &str,
        page: &FlowPage,
        bundle_session: Option<&str>,
        output: Option<Value>,
    ) -> std::result::Result<FlowResult, BridgeError> {
        let schema = self
            .lock()
            .get(id)
            .filter(|flow| {
                flow.entry.page == *page && flow.bundle_session.as_deref() == bundle_session
            })
            .map(|flow| flow.entry.output_schema.clone())
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::PermissionDenied))?;
        let result = if valid_value(&schema, output.as_ref().unwrap_or(&Value::Null)) {
            FlowResult {
                status: FlowStatus::Completed,
                output,
            }
        } else {
            conclusion(FlowStatus::Failed)
        };
        if !self.finish(id, result.clone()) {
            return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
        }
        Ok(result)
    }

    pub fn finish(&self, id: &str, result: FlowResult) -> bool {
        let mut flows = self.lock();
        let Some(root) = flows.remove(id) else {
            return false;
        };
        let mut closed = BTreeSet::from([id.to_owned()]);
        loop {
            let child = flows.iter().find_map(|(id, flow)| {
                flow.caller
                    .parent
                    .as_ref()
                    .filter(|parent| closed.contains(*parent))
                    .map(|_| id.clone())
            });
            let Some(id) = child else {
                break;
            };
            if let Some(child) = flows.remove(&id) {
                let status = if result.status == FlowStatus::Failed {
                    FlowStatus::Failed
                } else {
                    FlowStatus::Cancelled
                };
                let _ = child.answer.send(conclusion(status));
            }
            closed.insert(id);
        }
        let _ = root.answer.send(result);
        true
    }

    pub fn close_bundle(&self, session_id: &str, status: FlowStatus) {
        self.finish_matching(status, |flow| {
            flow.caller.bundle_session.as_deref() == Some(session_id)
                || flow.bundle_session.as_deref() == Some(session_id)
        });
    }

    pub fn end(&self) {
        self.finish_matching(FlowStatus::Cancelled, |_| true);
    }

    pub fn reconcile(&self, catalog: &UiCatalog) {
        self.finish_matching(FlowStatus::Failed, |flow| {
            let entry = &flow.entry;
            !catalog.plugins.iter().any(|plugin| {
                plugin.plugin_id == entry.page.plugin
                    && plugin.version == entry.provider_version
                    && plugin.extensions.platforms.contains(&entry.platform)
                    && plugin.extensions.contributions.iter().any(|c| {
                        c.kind == UiContributionKind::Flow
                            && c.id == entry.flow
                            && c.entry.as_deref() == Some(&entry.page.page)
                            && c.upgrade.is_none()
                    })
                    && plugin.extensions.contributions.iter().any(|c| {
                        c.kind == UiContributionKind::Page
                            && c.id == entry.page.page
                            && c.upgrade.is_none()
                    })
            })
        });
    }

    fn finish_matching(&self, status: FlowStatus, matches: impl Fn(&Active) -> bool) {
        let ids: Vec<_> = self
            .lock()
            .iter()
            .filter(|(_, flow)| matches(flow))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.finish(&id, conclusion(status.clone()));
        }
    }
}

impl BundleBridge {
    pub(super) fn prepare_flow_open(
        &self,
        request: &mut super::OpenRequest,
        viewer: &str,
    ) -> crate::error::Result<Option<(String, FlowPage)>> {
        let Some(id) = request.flow_id.take() else {
            return Ok(None);
        };
        if request.presentation != super::BridgePresentation::Page
            || !self
                .plugin_host
                .profile()
                .is_some_and(|p| p.flow_modal_stack)
        {
            return Err(super::invalid());
        }
        let page = FlowPage {
            app: self.app_id.clone(),
            viewer: viewer.to_owned(),
            plugin: request.plugin_id.clone(),
            page: request.contribution_id.clone(),
            conversation: request.conversation.as_ref().map(|c| c.id.clone()),
        };
        request.arguments = self
            .flows
            .entry_arguments(&id, &page)
            .ok_or_else(super::invalid)?;
        Ok(Some((id, page)))
    }

    pub(super) async fn start_flow(
        &self,
        host: &dyn super::BundleHost,
        context: &super::SessionContext,
        session_id: &str,
        hello: &super::HelloResult,
        params: super::FlowStartParams,
    ) -> std::result::Result<Value, BridgeError> {
        if !hello.methods.contains(&super::BridgeMethod::FlowStart) {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        let reference = flare_im_plugin_sdk_protocol::manifest::FlowRef {
            plugin_id: params.plugin_id.clone(),
            flow: params.flow.clone(),
        };
        let (provider, parent) = self
            .plugin_host
            .bundles
            .sessions
            .with(session_id, |session| {
                session
                    .grant
                    .resolve_flow_plugin_id(&reference)
                    .map(|provider| (provider.to_owned(), session.flow_id.clone()))
            })
            .flatten()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::NotFound))?;
        let result = host
            .flow_start(
                FlowCaller {
                    page: context.into(),
                    parent,
                    bundle_session: Some(session_id.to_owned()),
                    recovery_key: Some(recovery_key(context, &hello.arguments)),
                    locale: hello.locale.clone(),
                },
                params,
                provider,
            )
            .await?;
        serde_json::to_value(result).map_err(|_| BridgeError::new(BridgeErrorCode::Internal))
    }

    pub(super) fn complete_flow(
        &self,
        context: &super::SessionContext,
        session_id: &str,
        output: Option<Value>,
    ) -> std::result::Result<Value, BridgeError> {
        if !self
            .plugin_host
            .profile()
            .is_some_and(|p| p.flow_modal_stack)
        {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        let id = self
            .plugin_host
            .bundles
            .sessions
            .with(session_id, |session| session.flow_id.clone())
            .flatten()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::PermissionDenied))?;
        self.flows
            .complete(&id, &context.into(), Some(session_id), output)?;
        Ok(Value::Null)
    }

    pub(super) async fn recover_flows(&self, session_id: &str) {
        let Some(records) = &self.flow_records else {
            return;
        };
        let opening = self
            .plugin_host
            .bundles
            .sessions
            .with(session_id, |session| {
                session.begin_flow_recovery().then(|| {
                    (
                        session.context.clone(),
                        recovery_key(&session.context, &session.hello().arguments),
                    )
                })
            })
            .flatten();
        let Some((context, key)) = opening else {
            return;
        };
        let results = self
            .session_guard
            .run(async {
                self.session_guard
                    .ensure_unchanged(Some(&context.viewer))
                    .await?;
                records.recover(&context, &key).await
            })
            .await;
        if let Ok(results) = results {
            for result in results {
                if !self
                    .plugin_host
                    .bundles
                    .sessions
                    .with(session_id, |session| {
                        session.subscribed(super::BridgeEvent::FlowResult)
                    })
                    .unwrap_or(false)
                {
                    return;
                }
                let envelope =
                    super::bundle::events::envelope(super::BridgeEvent::FlowResult, json!(result));
                self.emit_bundle(session_id, serde_json::to_string(&envelope).ok(), None);
            }
        }
    }
}
