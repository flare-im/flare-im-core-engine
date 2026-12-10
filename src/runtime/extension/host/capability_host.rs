//! The host's part of plugin capabilities across sessions: requests waiting
//! for `plugin.capability_complete`, the default event host, an embedder's
//! own host.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;
use zeroize::Zeroize;

use crate::application::commands::extension::capability_host::*;
use crate::events::{EventBus, PluginEvent, PublishOutcome, SdkEvent};

/// How long the engine waits for the host's part: it is the viewer's time
/// (framing a document, entering a secret).
const HOST_ANSWER_TIMEOUT: Duration = Duration::from_secs(600);
/// Requests waiting for the host at once; more means the host does not
/// answer, and new ones fail as unavailable.
const MAX_PENDING_HOST_REQUESTS: usize = 8;
// ---------- The default host: events and completions ----------

/// Host requests waiting for `plugin.capability_complete`, shared by every
/// session of a client.
#[derive(Default)]
pub struct CapabilityHostRequests {
    next_request_id: AtomicU64,
    pending: Mutex<HashMap<u64, Waiting>>,
}

/// A request the host has not answered yet, as its event carried it.
struct Waiting {
    sender: oneshot::Sender<HostReply>,
    method: String,
    request: Value,
    protected_read: Option<ProtectedRead>,
    expires_at_ms: u64,
}

#[derive(Clone)]
pub(crate) struct ProtectedRead {
    pub session_id: String,
    pub context: crate::extension::capability::bundle::broker::SessionContext,
    pub image: Arc<ProtectedImage>,
}

pub(crate) struct ProtectedImage {
    pub bytes: zeroize::Zeroizing<Vec<u8>>,
    pub content_type: &'static str,
}

/// An answer may contain one-use credentials, including a late or malformed answer.
pub(crate) struct HostReply(pub(crate) Value);

impl Drop for HostReply {
    fn drop(&mut self) {
        fn wipe(value: &mut Value) {
            match value {
                Value::String(value) => value.zeroize(),
                Value::Array(items) => items.iter_mut().for_each(wipe),
                Value::Object(fields) => {
                    std::mem::take(fields)
                        .into_iter()
                        .for_each(|(mut key, mut value)| {
                            key.zeroize();
                            wipe(&mut value);
                        })
                }
                _ => {}
            }
        }
        wipe(&mut self.0);
    }
}

impl CapabilityHostRequests {
    pub(crate) fn protected_read(&self, request_id: u64) -> Option<ProtectedRead> {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&request_id)
            .filter(|waiting| {
                waiting.method == "viewProtected"
                    && waiting.expires_at_ms > crate::runtime::executor::now_millis()
            })
            .and_then(|waiting| waiting.protected_read.clone())
    }

    /// Hand back the host's `result` for `request_id`; `false` when no such
    /// request is waiting (unknown, already answered, or given up).
    pub fn complete(&self, request_id: u64, result: Value) -> bool {
        let result = HostReply(result);
        let sender = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&request_id);
        sender.is_some_and(|waiting| waiting.sender.send(result).is_ok())
    }

    /// The requests still waiting for the host, oldest first, as
    /// `(requestId, method, request)`: each leaves once answered.
    pub fn waiting(&self) -> Vec<(u64, String, Value)> {
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let mut waiting: Vec<_> = pending
            .iter()
            .map(|(id, w)| (*id, w.method.clone(), w.request.clone()))
            .collect();
        waiting.sort_by_key(|(id, ..)| *id);
        waiting
    }

    /// Publish a notice the host does not answer: its id is one nothing waits
    /// on, so an answer is refused like a late one.
    pub(crate) fn notify(&self, bus: &EventBus, method: &str, request: Value) {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = bus.publish(SdkEvent::Plugin(PluginEvent::CapabilityRequest {
            request_id,
            method: method.to_owned(),
            request,
        }));
    }

    /// Publish the request and wait for the host's answer; `None` when no
    /// one listens, the host does not answer in time, or too many wait.
    pub(crate) async fn ask(
        self: &Arc<Self>,
        bus: &EventBus,
        method: &str,
        request: Value,
    ) -> Option<HostReply> {
        self.ask_scoped(bus, method, request, None).await
    }

    pub(crate) async fn ask_scoped(
        self: &Arc<Self>,
        bus: &EventBus,
        method: &str,
        request: Value,
        protected_read: Option<ProtectedRead>,
    ) -> Option<HostReply> {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            if pending.len() >= MAX_PENDING_HOST_REQUESTS {
                tracing::warn!(
                    target: "flare_sdk.plugin",
                    pending = pending.len(),
                    "plugin capability requests are piling up unanswered by the host"
                );
                return None;
            }
            pending.insert(
                request_id,
                Waiting {
                    sender: tx,
                    method: method.to_owned(),
                    request: request.clone(),
                    protected_read,
                    expires_at_ms: crate::runtime::executor::now_millis()
                        .saturating_add(HOST_ANSWER_TIMEOUT.as_secs() * 1000),
                },
            );
        }
        let _guard = PendingRequest {
            requests: Arc::clone(self),
            request_id,
        };
        let published = bus.publish(SdkEvent::Plugin(PluginEvent::CapabilityRequest {
            request_id,
            method: method.to_owned(),
            request,
        }));
        if !matches!(published, PublishOutcome::Published { .. }) {
            return None;
        }
        match crate::runtime::executor::timeout(HOST_ANSWER_TIMEOUT, rx).await {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }
}

/// Drops a request nobody waits for any more (answered, timed out, or the
/// session ended), so a late completion is refused.
struct PendingRequest {
    requests: Arc<CapabilityHostRequests>,
    request_id: u64,
}

impl Drop for PendingRequest {
    fn drop(&mut self) {
        self.requests
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.request_id);
    }
}

/// The host as the bindings see it: each part a `plugin.capability_request`
/// event whose answer comes back through `plugin.capability_complete`.
///
/// | method | request | result |
/// |---|---|---|
/// | `consent` | [`CapabilityConsentPrompt`] | `{decision: "once" \| "always" \| "deny"}` |
/// | `captureDocument` | [`DocumentCapturePrompt`] | `{file: {fileName, contentType, bytes}}` |
/// | `pickFile` | [`FilePickPrompt`] | `{file: {fileName, contentType, bytes}}` |
/// | `locateOnce` | [`LocationPrompt`] | `{location: {latitude, longitude, accuracyM?}}` |
/// | `collectSealed` | `{pluginId, kind, prompt}` | `{secret: string}` |
/// | `viewProtected` | `{pluginId, fileId}` | `{opened: true}` |
/// | `openFlow` | `{flowId, pluginId, page, arguments, locale, conversationId, parentFlowId}` | `{cancelled: true}` or `{unavailable: true}` |
/// | `closeFlow` | `{flowId}` (notice) | none |
/// | `reauthenticate` | `{pluginId, action, challengeOperation, completeOperation, expectedRevision, purpose, challenge}` | `{completion: object}` |
///
/// Any result may instead be `{cancelled: true}` (the viewer backed out) or
/// `{unavailable: true}` (the host could not).
pub(crate) struct EventCapabilityHost {
    pub requests: Arc<CapabilityHostRequests>,
    pub bus: EventBus,
}

impl EventCapabilityHost {
    async fn ask<T: DeserializeOwned>(
        &self,
        method: &str,
        request: impl Serialize,
        key: &str,
    ) -> CapabilityHostAnswer<T> {
        let Ok(request) = serde_json::to_value(request) else {
            return CapabilityHostAnswer::Unavailable;
        };
        let result = self
            .requests
            .ask(&self.bus, method, request)
            .await
            .map(|mut result| std::mem::take(&mut result.0));
        read_answer(result, key)
    }
}

/// The host's result for a request whose answer sits under `key`.
pub(crate) fn read_answer<T: DeserializeOwned>(
    result: Option<Value>,
    key: &str,
) -> CapabilityHostAnswer<T> {
    let Some(result) = result else {
        return CapabilityHostAnswer::Unavailable;
    };
    if result.get("cancelled") == Some(&Value::Bool(true)) {
        return CapabilityHostAnswer::Cancelled;
    }
    match result
        .get(key)
        .cloned()
        .map(crate::domain::content::policy::json::from_value::<T>)
    {
        Some(Ok(value)) => CapabilityHostAnswer::Done(value),
        _ => CapabilityHostAnswer::Unavailable,
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl PluginCapabilityHost for EventCapabilityHost {
    async fn consent(&self, prompt: CapabilityConsentPrompt) -> ConsentDecision {
        match self
            .ask::<ConsentDecision>("consent", prompt, "decision")
            .await
        {
            CapabilityHostAnswer::Done(decision) => decision,
            CapabilityHostAnswer::Cancelled | CapabilityHostAnswer::Unavailable => {
                ConsentDecision::Deny
            }
        }
    }
    async fn capture_document(
        &self,
        prompt: DocumentCapturePrompt,
    ) -> CapabilityHostAnswer<CapturedFile> {
        self.ask("captureDocument", prompt, "file").await
    }
    async fn pick_file(&self, prompt: FilePickPrompt) -> CapabilityHostAnswer<CapturedFile> {
        self.ask("pickFile", prompt, "file").await
    }
    async fn scan_code(&self, plugin_id: &str) -> CapabilityHostAnswer<String> {
        self.ask("scanCode", json!({"pluginId": plugin_id}), "text")
            .await
    }
    async fn locate_once(&self, prompt: LocationPrompt) -> CapabilityHostAnswer<LocationFix> {
        self.ask("locateOnce", prompt, "location").await
    }
}

/// Where the host's part lives across sessions (inside the client's
/// [`crate::runtime::extension::host::PluginHostSlot`]): the requests waiting for completions, and an
/// embedder's own host when one is installed.
#[derive(Default)]
pub(crate) struct CapabilityHostSlot {
    pub requests: Arc<CapabilityHostRequests>,
    custom: RwLock<Option<Arc<dyn PluginCapabilityHost>>>,
}

impl std::fmt::Debug for CapabilityHostSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapabilityHostSlot")
            .field("custom", &self.custom().is_some())
            .finish_non_exhaustive()
    }
}

impl CapabilityHostSlot {
    pub fn set(&self, host: Option<Arc<dyn PluginCapabilityHost>>) {
        *self.custom.write().unwrap_or_else(PoisonError::into_inner) = host;
    }
    pub fn custom(&self) -> Option<Arc<dyn PluginCapabilityHost>> {
        self.custom
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/runtime/extension/host/capability_host/tests.rs"]
mod tests;
