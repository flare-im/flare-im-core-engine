//! The host's part of plugin capabilities across sessions: requests waiting
//! for `plugin.capability_complete`, the default event host, an embedder's
//! own host, and the payment orders and continuations the engine holds.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use flare_im_plugin_protocol::ui::{PaymentConfirmationOrder, UiPageTransition};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;

use crate::application::commands::capability_host::*;
use crate::events::{EventBus, PluginEvent, PublishOutcome, SdkEvent};

/// How long the engine waits for the host's part: it is the viewer's time
/// (framing a document, typing a payment password).
const HOST_ANSWER_TIMEOUT: Duration = Duration::from_secs(600);
/// Requests waiting for the host at once; more means the host does not
/// answer, and new ones fail as unavailable.
const MAX_PENDING_HOST_REQUESTS: usize = 8;
/// Page action continuations held for payment orders at once.
const MAX_HELD_PAYMENT_CONTINUATIONS: usize = 32;
/// Payment orders recorded at once.
const MAX_RECORDED_PAYMENT_ORDERS: usize = 32;
/// How long after its order runs out a held continuation is still kept: the
/// transient operation may have been accepted just before the expiry.
const HELD_CONTINUATION_GRACE_MS: i64 = 10 * 60 * 1000;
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
    sender: oneshot::Sender<Value>,
    method: String,
    request: Value,
}

impl CapabilityHostRequests {
    /// Hand back the host's `result` for `request_id`; `false` when no such
    /// request is waiting (unknown, already answered, or given up).
    pub fn complete(&self, request_id: u64, result: Value) -> bool {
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
    fn notify(&self, bus: &EventBus, method: &str, request: Value) {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = bus.publish(SdkEvent::Plugin(PluginEvent::CapabilityRequest {
            request_id,
            method: method.to_owned(),
            request,
        }));
    }

    /// Publish the request and wait for the host's answer; `None` when no
    /// one listens, the host does not answer in time, or too many wait.
    async fn ask(self: &Arc<Self>, bus: &EventBus, method: &str, request: Value) -> Option<Value> {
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
                Waiting { sender: tx, method: method.to_owned(), request: request.clone() },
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
        match crate::domain::util::time::timeout(HOST_ANSWER_TIMEOUT, rx).await {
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
/// | `confirmPayment` | [`PaymentConfirmationPrompt`], `reportsOutcome: true` | `{confirmation: {...}}` |
/// | `paymentSettled` | [`PaymentSettled`] (a notice) | none |
/// | `locateOnce` | [`LocationPrompt`] | `{location: {latitude, longitude, accuracyM?}}` |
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
        read_answer(self.requests.ask(&self.bus, method, request).await, key)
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
        .map(crate::domain::util::json::from_value::<T>)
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
    async fn confirm_payment(
        &self,
        prompt: PaymentConfirmationPrompt,
    ) -> CapabilityHostAnswer<Map<String, Value>> {
        let Ok(mut request) = serde_json::to_value(prompt) else {
            return CapabilityHostAnswer::Unavailable;
        };
        // An older engine sends no `paymentSettled`: hosts keep the panel busy
        // after answering only when the request says one follows.
        request["reportsOutcome"] = Value::Bool(true);
        self.ask("confirmPayment", request, "confirmation").await
    }
    async fn locate_once(&self, prompt: LocationPrompt) -> CapabilityHostAnswer<LocationFix> {
        self.ask("locateOnce", prompt, "location").await
    }
    async fn payment_settled(&self, settled: PaymentSettled) {
        if let Ok(request) = serde_json::to_value(settled) {
            self.requests.notify(&self.bus, "paymentSettled", request);
        }
    }
}

/// Where the host's part lives across sessions (inside the client's
/// [`super::PluginHostSlot`]): the requests waiting for completions, and an
/// embedder's own host when one is installed.
#[derive(Default)]
pub(crate) struct CapabilityHostSlot {
    pub confirmation_driver: std::sync::OnceLock<Arc<dyn ConfirmationDriver>>,
    pub requests: Arc<CapabilityHostRequests>,
    custom: RwLock<Option<Arc<dyn PluginCapabilityHost>>>,
    /// Page action continuations waiting for their payment confirmation.
    pub payments: PaymentContinuations,
    /// Payment orders as operation results brought them through Core.
    pub orders: PaymentOrders,
}

/// The payment orders the engine received in operation results, the only
/// orders it confirms: a host or a bundle names one by id, never supplies
/// one. Kept per tenant, viewer, plugin and order id while open, until every
/// result that handed it out has been used up by a paid confirmation.
#[derive(Default)]
pub(crate) struct PaymentOrders {
    recorded: Mutex<HashMap<HeldPaymentKey, RecordedOrder>>,
}

/// An order, the page (of its plugin) whose action asked for it, and how many
/// results handed it out that no paid confirmation used up yet.
type RecordedOrder = (PaymentConfirmationOrder, Option<String>, u32);

impl PaymentOrders {
    /// Record `order`, asked for by an action of `page` when one is known;
    /// run-out orders are dropped, and past [`MAX_RECORDED_PAYMENT_ORDERS`]
    /// the one running out first goes.
    pub fn record(
        &self,
        key: HeldPaymentKey,
        order: PaymentConfirmationOrder,
        page: Option<String>,
        now_ms: i64,
    ) {
        let mut recorded = self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
        recorded.retain(|_, (order, _, _)| order.is_open(now_ms));
        if recorded.len() >= MAX_RECORDED_PAYMENT_ORDERS && !recorded.contains_key(&key) {
            let first = recorded
                .iter()
                .min_by_key(|(_, (order, _, _))| order.expires_at_ms)
                .map(|(key, _)| key.clone());
            if let Some(first) = first {
                recorded.remove(&first);
            }
        }
        // Handed out again (a second press): one more confirmation may pay it.
        let handed = recorded.get(&key).map_or(0, |(_, _, handed)| *handed);
        recorded.insert(key, (order, page, handed.saturating_add(1)));
    }

    /// The order recorded for `key`, with the page whose action asked for it.
    pub fn get(&self, key: &HeldPaymentKey) -> Option<(PaymentConfirmationOrder, Option<String>)> {
        self.recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .map(|(order, page, _)| (order.clone(), page.clone()))
    }

    /// A confirmation of the order for `key` paid: it uses up one result that
    /// handed the order out, and the order is forgotten with the last. A
    /// confirmation from another press of the same order is thus never
    /// refused as an unknown order because this one paid first.
    pub fn paid(&self, key: &HeldPaymentKey) {
        let mut recorded = self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
        match recorded.get_mut(key) {
            Some((_, _, handed)) if *handed > 1 => *handed -= 1,
            _ => {
                recorded.remove(key);
            }
        }
    }
}

/// Which payment order a held continuation belongs to: the tenant and viewer
/// it was asked for and the plugin and order id it names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct HeldPaymentKey {
    tenant: String,
    viewer: String,
    plugin_id: String,
    order_id: String,
}

impl HeldPaymentKey {
    pub fn new(tenant: &str, viewer: &str, plugin_id: &str, order_id: &str) -> Self {
        Self {
            tenant: tenant.to_owned(),
            viewer: viewer.to_owned(),
            plugin_id: plugin_id.to_owned(),
            order_id: order_id.to_owned(),
        }
    }
}

struct HeldPaymentContinuation {
    origin: PageContinuationOrigin,
    continuation: UiPageTransition,
    /// The order's expiry plus [`HELD_CONTINUATION_GRACE_MS`]: a payment
    /// confirmed just before its order ran out still continues.
    keep_until_ms: i64,
}

/// A page action's continuation (the page it opens next, or the durable
/// action it runs next) held while the payment order its operation answered
/// with waits for the viewer. It runs after that order's transient
/// operation succeeded, never on a refusal, a cancel or a failure; a failed
/// confirmation keeps it for another try of the same order.
#[derive(Default)]
pub(crate) struct PaymentContinuations {
    held: Mutex<HashMap<HeldPaymentKey, HeldPaymentContinuation>>,
}

impl PaymentContinuations {
    /// Hold `continuation` for the order `key` names until a little after
    /// `expires_at_ms`. Run-out entries are dropped; past
    /// [`MAX_HELD_PAYMENT_CONTINUATIONS`] the one running out first goes.
    pub fn hold(
        &self,
        key: HeldPaymentKey,
        origin: PageContinuationOrigin,
        continuation: UiPageTransition,
        expires_at_ms: i64,
        now_ms: i64,
    ) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|_, entry| entry.keep_until_ms > now_ms);
        if held.len() >= MAX_HELD_PAYMENT_CONTINUATIONS && !held.contains_key(&key) {
            let first = held
                .iter()
                .min_by_key(|(_, entry)| entry.keep_until_ms)
                .map(|(key, _)| key.clone());
            if let Some(first) = first {
                held.remove(&first);
            }
        }
        held.insert(
            key,
            HeldPaymentContinuation {
                origin,
                continuation,
                keep_until_ms: expires_at_ms.saturating_add(HELD_CONTINUATION_GRACE_MS),
            },
        );
    }

    /// Take the continuation held for `key`, once.
    pub fn take(
        &self,
        key: &HeldPaymentKey,
        now_ms: i64,
    ) -> Option<(PageContinuationOrigin, UiPageTransition)> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = held.remove(key)?;
        held.retain(|_, entry| entry.keep_until_ms > now_ms);
        Some((entry.origin, entry.continuation))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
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

/// The page a page action ran on, which its continuation follows from.
#[derive(Clone, Debug)]
pub(crate) struct PageContinuationOrigin {
    pub plugin_id: String,
    /// The page (of `plugin_id`) the action is declared on: the one whose
    /// words a refusal of it comes back with.
    pub page: String,
    pub platform: flare_im_plugin_protocol::manifest::ClientPlatform,
    pub conversation_id: Option<String>,
    pub user_gesture: bool,
    /// The language the viewer asked the action in (`locale` of the request).
    pub locale: String,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn host_results_read_as_done_cancelled_or_unavailable() {
        assert_eq!(
            read_answer::<ConsentDecision>(Some(json!({"decision": "once"})), "decision"),
            CapabilityHostAnswer::Done(ConsentDecision::Once)
        );
        assert_eq!(
            read_answer::<ConsentDecision>(Some(json!({"decision": "always"})), "decision"),
            CapabilityHostAnswer::Done(ConsentDecision::Always)
        );
        assert_eq!(
            read_answer::<ConsentDecision>(Some(json!({"decision": "deny"})), "decision"),
            CapabilityHostAnswer::Done(ConsentDecision::Deny)
        );
        assert_eq!(
            read_answer::<ConsentDecision>(Some(json!({"granted": true})), "decision"),
            CapabilityHostAnswer::Unavailable,
            "only a decision answers the consent question"
        );
        assert_eq!(
            read_answer::<ConsentDecision>(Some(json!({"cancelled": true})), "decision"),
            CapabilityHostAnswer::Cancelled
        );
        assert_eq!(
            read_answer::<ConsentDecision>(Some(json!({"unavailable": true})), "decision"),
            CapabilityHostAnswer::Unavailable
        );
        assert_eq!(
            read_answer::<ConsentDecision>(None, "decision"),
            CapabilityHostAnswer::Unavailable
        );
        assert_eq!(
            read_answer::<LocationFix>(
                Some(json!({"location": {"latitude": 1.0, "longitude": 2.0, "altitude": 3}})),
                "location"
            ),
            CapabilityHostAnswer::Unavailable,
            "unknown fields are refused"
        );
    }

    #[tokio::test]
    async fn a_host_answer_reaches_the_waiting_request_once() {
        let requests = Arc::new(CapabilityHostRequests::default());
        let bus = EventBus::new();
        let mut events = bus.subscribe();
        let waiting = {
            let requests = Arc::clone(&requests);
            let bus = bus.clone();
            tokio::spawn(async move {
                requests
                    .ask(&bus, "locateOnce", json!({"pluginId": "example.checkin"}))
                    .await
            })
        };
        let request_id = loop {
            if let Ok(SdkEvent::Plugin(PluginEvent::CapabilityRequest {
                request_id,
                method,
                request,
            })) = events.recv().await
            {
                assert_eq!(method, "locateOnce");
                assert_eq!(request["pluginId"], "example.checkin");
                break request_id;
            }
        };
        let answer = json!({"location": {"latitude": 1.0, "longitude": 2.0}});
        assert!(requests.complete(request_id, answer.clone()));
        assert_eq!(waiting.await.unwrap(), Some(answer));
        assert!(!requests.complete(request_id, json!({})), "answered once");
    }

    #[tokio::test]
    async fn without_a_listener_the_request_is_unavailable_at_once() {
        let requests = Arc::new(CapabilityHostRequests::default());
        assert_eq!(
            requests.ask(&EventBus::new(), "consent", json!({})).await,
            None
        );
        assert!(requests.pending.lock().unwrap().is_empty());
    }
}
