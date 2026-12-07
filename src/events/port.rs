//! Event handle, publication and subscription contracts.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use flare_im_core_protocol_grpc_types::common::{
    CustomEvent, MessageRecallEvent, ReadReceiptEvent, SendAck, TypingAggregatePacket,
    TypingStatePacket,
};
use tokio::sync::{Notify, broadcast, mpsc};

use crate::domain::link::event::ConnectionStatus;
use crate::domain::message::event::CommittedMessage;
use crate::domain::people::event::NameChange;
use crate::domain::{IMMessage, SyncState};

use super::selector::{
    CustomEventSelector, EventFilter, ExtensionEventType, MessageEventType, NotificationEventType,
    PluginEventType, SdkEventKind, SdkEventType,
};
use super::types::{
    MessageEvent, NotificationEvent, PluginEvent, PluginRealtime, SdkEvent, SyncNotify, SyncPhase,
};

pub(crate) static RAW_SUBSCRIBER_DROPPED: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishOutcome {
    Published { receiver_count: usize },
    DroppedSilentSync,
    DroppedByMiddleware,
    NoReceivers,
}

/// Shared by an engine, queued deliveries and binding receivers for its account.
#[derive(Clone)]
pub(crate) struct SessionLifetime(Arc<SessionEventState>);

struct SessionEventState {
    retired: tokio::sync::watch::Sender<bool>,
    callback_drops: AtomicU64,
    pending_callback_drops: AtomicU64,
    replay_drops: AtomicU64,
}

impl Default for SessionLifetime {
    fn default() -> Self {
        Self(Arc::new(SessionEventState {
            retired: tokio::sync::watch::channel(false).0,
            callback_drops: AtomicU64::new(0),
            pending_callback_drops: AtomicU64::new(0),
            replay_drops: AtomicU64::new(0),
        }))
    }
}

impl SessionLifetime {
    pub(crate) fn retired(&self) -> bool {
        *self.0.retired.borrow()
    }
    pub(crate) fn retire(&self) {
        self.0.retired.send_replace(true);
    }
    pub(crate) fn callback_dropped(&self) -> u64 {
        self.0
            .pending_callback_drops
            .fetch_add(1, Ordering::Relaxed);
        self.0.callback_drops.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(crate) fn take_callback_drops(&self) -> u64 {
        self.0.pending_callback_drops.swap(0, Ordering::AcqRel)
    }

    pub(crate) fn replay_dropped(&self) -> u64 {
        self.0.replay_drops.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(crate) async fn until_retired<T>(
        &self,
        operation: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        let mut rx = self.0.retired.subscribe();
        tokio::select! {
            biased;
            _ = rx.wait_for(|retired| *retired) => None,
            value = operation => (!self.retired()).then_some(value),
        }
    }
}

pub(crate) type FnConnected = Arc<dyn Fn() + Send + Sync>;
pub(crate) type FnConnectionStatus = Arc<dyn Fn(ConnectionStatus) + Send + Sync>;
pub(crate) type FnSyncStateChanged = Arc<dyn Fn(SyncState) + Send + Sync>;
pub(crate) type FnMessage = Arc<dyn Fn(IMMessage) + Send + Sync>;
pub(crate) type FnMessageBatch = Arc<dyn Fn(Vec<IMMessage>) + Send + Sync>;
pub(crate) type FnSendAck = Arc<dyn Fn(SendAck) + Send + Sync>;
pub(crate) type FnSendFailed = Arc<dyn Fn(String, String) + Send + Sync>;
pub(crate) type FnRecalled = Arc<dyn Fn(String, MessageRecallEvent) + Send + Sync>;
pub(crate) type FnTyping = Arc<dyn Fn(String, TypingStatePacket) + Send + Sync>;
pub(crate) type FnTypingAggregate = Arc<dyn Fn(String, TypingAggregatePacket) + Send + Sync>;
pub(crate) type FnReadReceipt = Arc<dyn Fn(String, ReadReceiptEvent) + Send + Sync>;
pub(crate) type FnConversationIds = Arc<dyn Fn(Vec<String>) + Send + Sync>;
pub(crate) type FnConversationId = Arc<dyn Fn(String) + Send + Sync>;
pub(crate) type FnConversationUnreadCountChanged = Arc<dyn Fn(String, u32) + Send + Sync>;
pub(crate) type FnExtension = Arc<dyn Fn(String, String, Vec<u8>) + Send + Sync>;
pub(crate) type FnNotification = Arc<dyn Fn(IMMessage) + Send + Sync>;
pub(crate) type FnSyncPhase = Arc<dyn Fn(SyncPhase) + Send + Sync>;
pub(crate) type FnSyncProgress = Arc<dyn Fn(String, f32, String) + Send + Sync>;
pub(crate) type FnAny = Arc<dyn Fn(Arc<SdkEvent>) + Send + Sync>;

pub(crate) enum Callback {
    ConnectionStatus(FnConnectionStatus),
    SyncStateChanged(FnSyncStateChanged),
    Message(FnMessage),
    MessageBatch(FnMessageBatch),
    SendAck(FnSendAck),
    SendFailed(FnSendFailed),
    Recalled(FnRecalled),
    Typing(FnTyping),
    TypingAggregate(FnTypingAggregate),
    ReadReceipt(FnReadReceipt),
    ConversationSynced(FnConversationIds),
    ConversationCreated(FnConversationId),
    ConversationUpdated(FnConversationId),
    ConversationUnreadCountChanged(FnConversationUnreadCountChanged),
    ConversationDeleted(FnConversationId),
    Extension(FnExtension),
    Notification(FnNotification),
    SyncStarted(FnConnected),
    SyncFinished(FnSyncPhase),
    SyncFailed(FnSendFailed),
    SyncProgress(FnSyncProgress),
    SyncTaskCompleted(FnConversationId),
    Filter(EventFilter, FnAny),
    Any(FnAny),
}

pub(crate) trait EventPublisher {
    fn emit(&self, event: SdkEvent) -> PublishOutcome;
}

pub(crate) trait EventBusBackend: EventPublisher + Send + Sync {
    fn subscribe(&self, filter: EventFilter) -> EventReceiver;
    fn subscribe_shared(&self, filter: EventFilter) -> SharedEventReceiver;
    fn register(&self, callback: Callback) -> Subscription;
    fn lifetime(&self) -> &SessionLifetime;
    fn publish_name_change(&self, change: NameChange);
    fn subscribe_name_changes(&self) -> NameChangeReceiver;
    fn committed_receiver(&self) -> broadcast::Receiver<Arc<[CommittedMessage]>>;
    fn notify_committed(&self, messages: &[IMMessage]);
}

/// Publication authority held by an engine or a standalone event bus.
#[doc(hidden)]
#[derive(Clone)]
pub struct EventBusPublisher;

/// Subscription authority for an active account event stream.
#[doc(hidden)]
#[derive(Clone)]
pub struct EventBusSubscriber;

/// Cloneable event bus. Only the publishing form can emit events.
#[derive(Clone)]
pub struct EventBus<Access = EventBusPublisher>(
    Arc<dyn EventBusBackend>,
    std::marker::PhantomData<Access>,
);

/// Subscribe to an account's events.
///
/// ```compile_fail
/// use flare_im_core_engine::event::{SdkEvent, SessionEvents};
/// fn publish(events: SessionEvents, event: SdkEvent) {
///     events.publish(event);
/// }
/// ```
pub type SessionEvents = EventBus<EventBusSubscriber>;

impl EventPublisher for EventBus {
    fn emit(&self, event: SdkEvent) -> PublishOutcome {
        self.0.emit(event)
    }
}

impl EventBus {
    pub(crate) fn from_backend(backend: Arc<dyn EventBusBackend>) -> Self {
        Self(backend, std::marker::PhantomData)
    }

    pub fn raw_subscriber_dropped_total() -> u64 {
        RAW_SUBSCRIBER_DROPPED.load(Ordering::Relaxed)
    }

    pub fn publish(&self, event: SdkEvent) -> PublishOutcome {
        self.emit(event)
    }

    pub fn publish_extension(
        &self,
        source: impl Into<String>,
        event_type: impl Into<String>,
        payload: impl Into<Vec<u8>>,
    ) -> PublishOutcome {
        self.publish(SdkEvent::custom_extension(source, event_type, payload))
    }

    pub(crate) fn into_session_events(self) -> SessionEvents {
        EventBus(self.0, std::marker::PhantomData)
    }

    pub(crate) fn lifetime(&self) -> &SessionLifetime {
        self.0.lifetime()
    }

    pub(crate) fn publish_name_change(&self, change: NameChange) {
        self.0.publish_name_change(change);
    }

    pub(crate) fn subscribe_name_changes(&self) -> NameChangeReceiver {
        self.0.subscribe_name_changes()
    }

    pub(crate) fn committed_receiver(&self) -> broadcast::Receiver<Arc<[CommittedMessage]>> {
        self.0.committed_receiver()
    }

    pub(crate) fn notify_committed(&self, messages: &[IMMessage]) {
        self.0.notify_committed(messages);
    }
}

impl<Access> EventBus<Access> {
    pub fn subscribe(&self) -> EventReceiver {
        self.subscribe_filter(EventFilter::Any)
    }

    pub fn subscribe_filter(&self, filter: impl Into<EventFilter>) -> FilteredEventReceiver {
        self.0.subscribe(filter.into())
    }

    pub fn subscribe_shared_raw(&self) -> SharedEventReceiver {
        self.subscribe_shared_filter(EventFilter::Any)
    }

    pub fn subscribe_shared_filter(&self, filter: impl Into<EventFilter>) -> SharedEventReceiver {
        self.0.subscribe_shared(filter.into())
    }

    pub fn subscribe_kind(&self, kind: SdkEventKind) -> FilteredEventReceiver {
        self.subscribe_filter(kind)
    }

    pub fn subscribe_event_type(&self, event_type: SdkEventType) -> FilteredEventReceiver {
        self.subscribe_filter(event_type)
    }

    // ---------- Connection ----------
    /// 注册「连接状态」回调（`connection://status`）。注册时已有状态的，立即补收一次最近的状态。
    pub fn on_connection_status<F>(&self, f: F) -> Subscription
    where
        F: Fn(ConnectionStatus) + Send + Sync + 'static,
    {
        self.0.register(Callback::ConnectionStatus(Arc::new(f)))
    }

    /// 注册「同步状态变更」回调
    pub fn on_sync_state_changed<F>(&self, f: F) -> Subscription
    where
        F: Fn(SyncState) + Send + Sync + 'static,
    {
        self.0.register(Callback::SyncStateChanged(Arc::new(f)))
    }

    // ---------- Message ----------
    /// 注册「收到一条新消息」回调（参数为 SDK 统一类型 IMMessage）
    pub fn on_message<F>(&self, f: F) -> Subscription
    where
        F: Fn(&IMMessage) + Send + Sync + 'static,
    {
        self.0.register(Callback::Message(Arc::new(move |m| f(&m))))
    }

    /// 注册「新消息批量」回调（同步或批量推送时一次多条，参数为 IMMessage 切片）
    pub fn on_message_batch<F>(&self, f: F) -> Subscription
    where
        F: Fn(&[IMMessage]) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::MessageBatch(Arc::new(move |msgs| {
                f(msgs.as_slice())
            })))
    }

    /// 注册「发送回执」回调
    pub fn on_send_ack<F>(&self, f: F) -> Subscription
    where
        F: Fn(&SendAck) + Send + Sync + 'static,
    {
        self.0.register(Callback::SendAck(Arc::new(move |a| f(&a))))
    }

    /// 注册「发送失败」回调
    pub fn on_send_failed<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, &str) + Send + Sync + 'static,
    {
        self.0.register(Callback::SendFailed(Arc::new(move |id, r| {
            f(id.as_str(), r.as_str())
        })))
    }

    /// 注册「消息撤回」回调
    pub fn on_recalled<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, &MessageRecallEvent) + Send + Sync + 'static,
    {
        self.0.register(Callback::Recalled(Arc::new(move |cid, e| {
            f(cid.as_str(), &e)
        })))
    }

    /// 注册「正在输入」回调（DATA realtime_control.typing）
    pub fn on_typing<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, &TypingStatePacket) + Send + Sync + 'static,
    {
        self.0.register(Callback::Typing(Arc::new(move |cid, e| {
            f(cid.as_str(), &e)
        })))
    }

    /// 注册「N 人正在输入」聚合回调（DATA realtime_control.typing_aggregate，超大群网关聚合下发）
    pub fn on_typing_aggregate<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, &TypingAggregatePacket) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::TypingAggregate(Arc::new(move |cid, e| {
                f(cid.as_str(), &e)
            })))
    }

    /// 注册「已读回执」回调（已读光标：会话 id + ReadReceiptEvent，对端已读到 read_seq）
    pub fn on_read_receipt<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, &ReadReceiptEvent) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::ReadReceipt(Arc::new(move |cid, e| {
                f(cid.as_str(), &e)
            })))
    }

    /// Plugin realtime packets (`im.realtime.deliver`); expired packets and
    /// non-object payloads never arrive.
    pub fn on_plugin_realtime<F>(&self, f: F) -> Subscription
    where
        F: Fn(&PluginRealtime) + Send + Sync + 'static,
    {
        self.on_event_type(
            SdkEventType::Plugin(PluginEventType::Realtime),
            move |event| {
                if let SdkEvent::Plugin(PluginEvent::Realtime(realtime)) = event.as_ref() {
                    f(realtime);
                }
            },
        )
    }

    /// The plugin entries a host lists changed. The callback receives the
    /// catalog projection version, including when availability alone changed.
    pub fn on_plugin_catalog_changed<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.on_event_type(
            SdkEventType::Plugin(PluginEventType::CatalogChanged),
            move |event| {
                if let SdkEvent::Plugin(PluginEvent::CatalogChanged { version }) = event.as_ref() {
                    f(version);
                }
            },
        )
    }

    /// The engine asks the host to do its part of a plugin host capability:
    /// `(requestId, method, request)`. Answer with
    /// `IMClient::complete_plugin_capability_request`.
    pub fn on_plugin_capability_request<F>(&self, f: F) -> Subscription
    where
        F: Fn(u64, &str, &serde_json::Value) + Send + Sync + 'static,
    {
        self.on_event_type(
            SdkEventType::Plugin(PluginEventType::CapabilityRequest),
            move |event| {
                if let SdkEvent::Plugin(PluginEvent::CapabilityRequest {
                    request_id,
                    method,
                    request,
                }) = event.as_ref()
                {
                    f(*request_id, method, request);
                }
            },
        )
    }

    /// Something for an open web bundle page: `(sessionId, envelope, close)`;
    /// see `PluginEvent::Bundle`.
    pub fn on_plugin_bundle_event<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, Option<&str>, Option<&str>) + Send + Sync + 'static,
    {
        self.on_event_type(
            SdkEventType::Plugin(PluginEventType::Bundle),
            move |event| {
                if let SdkEvent::Plugin(PluginEvent::Bundle {
                    session_id,
                    envelope,
                    close,
                }) = event.as_ref()
                {
                    f(session_id, envelope.as_deref(), close.as_deref());
                }
            },
        )
    }

    // ---------- Conversation ----------
    /// 注册「会话列表同步完成」回调
    pub fn on_conversation_synced<F>(&self, f: F) -> Subscription
    where
        F: Fn(&[String]) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::ConversationSynced(Arc::new(move |ids| {
                f(ids.as_slice())
            })))
    }

    /// 注册「新会话」回调
    pub fn on_conversation_created<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::ConversationCreated(Arc::new(move |cid| {
                f(cid.as_str())
            })))
    }

    /// 注册「会话更新」回调
    pub fn on_conversation_updated<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::ConversationUpdated(Arc::new(move |cid| {
                f(cid.as_str())
            })))
    }

    /// 注册「会话未读数变化」回调
    pub fn on_conversation_unread_count_changed<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, u32) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::ConversationUnreadCountChanged(Arc::new(
                move |cid: String, cnt: u32| f(cid.as_str(), cnt),
            )))
    }

    /// 注册「会话删除」回调
    pub fn on_conversation_deleted<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::ConversationDeleted(Arc::new(move |cid| {
                f(cid.as_str())
            })))
    }

    // ---------- Extension ----------
    /// 注册「扩展事件」回调
    pub fn on_extension<F>(&self, f: F) -> Subscription
    where
        F: Fn(&str, &str, &[u8]) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::Extension(Arc::new(move |s, t, p| {
                f(s.as_str(), t.as_str(), &p)
            })))
    }

    /// 注册某个扩展源 + 扩展事件类型的回调。
    pub fn on_extension_event<F>(
        &self,
        source: impl Into<String>,
        event_type: impl Into<String>,
        f: F,
    ) -> Subscription
    where
        F: Fn(&str, &str, &[u8]) + Send + Sync + 'static,
    {
        let event_type = SdkEventType::Extension(ExtensionEventType::named(source, event_type));
        self.on_event_type(event_type, move |event| {
            if let SdkEvent::Extension(extension) = event.as_ref() {
                f(
                    extension.source.as_str(),
                    extension.event_type.as_str(),
                    extension.payload.as_slice(),
                );
            }
        })
    }

    /// 注册 IM 下行 Notification 回调（与聊天 `on_message` 分离）。
    pub fn on_notification<F>(&self, f: F) -> Subscription
    where
        F: Fn(&IMMessage) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::Notification(Arc::new(move |m| f(&m))))
    }

    /// 注册某个 `NotificationContent.notification_type` 的回调。
    pub fn on_notification_type<F>(
        &self,
        notification_type: impl Into<String>,
        f: F,
    ) -> Subscription
    where
        F: Fn(&IMMessage) + Send + Sync + 'static,
    {
        let event_type =
            SdkEventType::Notification(NotificationEventType::notification_type(notification_type));
        self.on_event_type(event_type, move |event| {
            if let SdkEvent::Notification(NotificationEvent::Received { message }) = event.as_ref()
            {
                f(message.as_ref());
            }
        })
    }

    /// 注册某个 durable `CustomEvent` 的回调。
    pub fn on_custom_event<F>(&self, selector: impl Into<CustomEventSelector>, f: F) -> Subscription
    where
        F: Fn(&str, &CustomEvent) + Send + Sync + 'static,
    {
        let event_type = SdkEventType::Message(MessageEventType::CustomNamed(selector.into()));
        self.on_event_type(event_type, move |event| {
            if let SdkEvent::Message(MessageEvent::Custom {
                conversation_id,
                event,
            }) = event.as_ref()
            {
                f(conversation_id.as_str(), event);
            }
        })
    }

    // ---------- Sync ----------
    /// 注册「同步开始」回调
    pub fn on_sync_started<F>(&self, f: F) -> Subscription
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.0.register(Callback::SyncStarted(Arc::new(f)))
    }

    /// 注册「同步阶段结束」回调
    pub fn on_sync_finished<F>(&self, f: F) -> Subscription
    where
        F: Fn(SyncPhase) + Send + Sync + 'static,
    {
        self.0.register(Callback::SyncFinished(Arc::new(f)))
    }

    /// 注册「同步失败」回调
    pub fn on_sync_failed<F>(&self, f: F) -> Subscription
    where
        F: Fn(String, String) + Send + Sync + 'static,
    {
        self.0.register(Callback::SyncFailed(Arc::new(f)))
    }

    /// 注册「同步进度」回调
    pub fn on_sync_progress<F>(&self, f: F) -> Subscription
    where
        F: Fn(String, f32, String) + Send + Sync + 'static,
    {
        self.0.register(Callback::SyncProgress(Arc::new(f)))
    }

    /// 注册「同步单任务完成」回调
    pub fn on_sync_task_completed<F>(&self, f: F) -> Subscription
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        self.0.register(Callback::SyncTaskCompleted(Arc::new(f)))
    }

    // ---------- Raw / Any ----------
    /// 订阅原始事件流（每个订阅者独立 lossless queue）。
    pub fn subscribe_raw(&self) -> EventReceiver {
        self.subscribe()
    }

    /// 注册过滤后的事件回调。多个相同过滤器的回调会全部执行。
    pub fn on_event_filter<F>(&self, filter: impl Into<EventFilter>, f: F) -> Subscription
    where
        F: Fn(Arc<SdkEvent>) + Send + Sync + 'static,
    {
        self.0
            .register(Callback::Filter(filter.into(), Arc::new(f)))
    }

    /// 注册某个顶层事件域的回调。
    pub fn on_event_kind<F>(&self, kind: SdkEventKind, f: F) -> Subscription
    where
        F: Fn(Arc<SdkEvent>) + Send + Sync + 'static,
    {
        self.on_event_filter(kind, f)
    }

    /// 注册某个精确事件类型的回调。
    pub fn on_event_type<F>(&self, event_type: SdkEventType, f: F) -> Subscription
    where
        F: Fn(Arc<SdkEvent>) + Send + Sync + 'static,
    {
        self.on_event_filter(event_type, f)
    }

    /// 注册「任意事件」回调（拿到完整 SdkEvent，用于日志、审计或未分类扩展）
    pub fn on_any<F>(&self, f: F) -> Subscription
    where
        F: Fn(Arc<SdkEvent>) + Send + Sync + 'static,
    {
        self.0.register(Callback::Any(Arc::new(f)))
    }
}

/// Callback subscription handle.
///
/// Dropping the handle removes the callback from the EventBus. This keeps
/// hot-reload, screen remount, and long-running app sessions from accumulating
/// stale host callbacks.
pub struct Subscription {
    cleanup: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl Subscription {
    pub(crate) fn new(cleanup: impl FnOnce() + Send + 'static) -> Self {
        Self {
            cleanup: Some(Box::new(cleanup)),
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(cleanup) = self.cleanup.take() {
            cleanup();
        }
    }
}

/// One listener's pending changes: everything published since it last took them, merged into
/// one change, so a burst of writes costs one slot and nothing is ever dropped.
#[derive(Default)]
pub(crate) struct NameChangeInbox {
    pending: Mutex<NameChange>,
    pub(crate) wake: Notify,
}

impl NameChangeInbox {
    pub(crate) fn pending(&self) -> MutexGuard<'_, NameChange> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The receiving end of one listener (the view refresh worker).
pub(crate) struct NameChangeReceiver {
    pub(crate) inbox: Arc<NameChangeInbox>,
}

impl NameChangeReceiver {
    /// Waits until names change, then takes everything that changed since the last take.
    pub async fn recv(&self) -> NameChange {
        loop {
            if let Some(change) = self.try_recv() {
                return change;
            }
            self.inbox.wake.notified().await;
        }
    }

    /// Takes what changed since the last take, if anything did.
    pub fn try_recv(&self) -> Option<NameChange> {
        let change = std::mem::take(&mut *self.inbox.pending());
        (!change.is_empty()).then_some(change)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventReceiveError {
    Closed,
}

/// Shared raw event envelope for raw subscribers.
///
/// The core bus does not know platform JSON contracts, but it can provide a
/// per-published-event cache slot so binding layers serialize an event at most
/// once across raw subscribers.
pub struct RawSdkEvent {
    event: SdkEvent,
    json: OnceLock<Arc<str>>,
}

impl RawSdkEvent {
    fn new(event: SdkEvent) -> Self {
        Self {
            event,
            json: OnceLock::new(),
        }
    }

    pub(crate) fn from_event(event: SdkEvent) -> Self {
        Self::new(event)
    }

    pub fn event(&self) -> &SdkEvent {
        &self.event
    }

    pub fn cloned_event(&self) -> SdkEvent {
        self.event.clone()
    }

    /// Returns the canonical raw SDK event JSON for this event, computing it once.
    ///
    /// The serializer must produce the same raw event contract every time; this
    /// is a single-slot cache, not a cache keyed by platform-specific formats.
    pub fn cached_json<F>(&self, serialize: F) -> Arc<str>
    where
        F: FnOnce(&SdkEvent) -> String,
    {
        Arc::clone(
            self.json
                .get_or_init(|| Arc::<str>::from(serialize(self.event()))),
        )
    }
}

/// Bounded event receiver. Each subscription owns an independent queue.
pub struct EventReceiver {
    lifetime: SessionLifetime,
    rx: mpsc::Receiver<SdkEvent>,
    filter: EventFilter,
    lagged: Arc<AtomicBool>,
    dropped_events: Arc<AtomicU64>,
}

pub type FilteredEventReceiver = EventReceiver;

impl EventReceiver {
    pub fn new(
        rx: mpsc::Receiver<SdkEvent>,
        filter: EventFilter,
        lagged: Arc<AtomicBool>,
        dropped_events: Arc<AtomicU64>,
    ) -> Self {
        Self {
            lifetime: SessionLifetime::default(),
            rx,
            filter,
            lagged,
            dropped_events,
        }
    }

    pub(crate) fn with_lifetime(mut self, lifetime: SessionLifetime) -> Self {
        self.lifetime = lifetime;
        self
    }

    pub fn filter(&self) -> &EventFilter {
        &self.filter
    }

    pub async fn recv(&mut self) -> Result<SdkEvent, EventReceiveError> {
        if self.lifetime.retired() {
            return Err(EventReceiveError::Closed);
        }
        if let Some(event) = self.take_resync_event() {
            return Ok(event);
        }
        self.lifetime
            .until_retired(self.rx.recv())
            .await
            .flatten()
            .ok_or(EventReceiveError::Closed)
    }

    pub fn try_recv(&mut self) -> Result<SdkEvent, mpsc::error::TryRecvError> {
        if self.lifetime.retired() {
            return Err(mpsc::error::TryRecvError::Disconnected);
        }
        if let Some(event) = self.take_resync_event() {
            return Ok(event);
        }
        self.rx.try_recv()
    }

    fn take_resync_event(&self) -> Option<SdkEvent> {
        if !self.lagged.swap(false, Ordering::AcqRel) {
            return None;
        }
        let dropped_events = self.dropped_events.swap(0, Ordering::AcqRel).max(1);
        Some(SdkEvent::Sync(SyncNotify::ResyncNeeded {
            scope: "global".to_string(),
            reason: "event_queue_lagged".to_string(),
            dropped_events,
        }))
    }
}

/// Shared raw event receiver used by platform bridges that can reuse cached
/// serialized payloads across multiple subscribers.
pub struct SharedEventReceiver {
    lifetime: SessionLifetime,
    rx: mpsc::Receiver<Arc<RawSdkEvent>>,
    filter: EventFilter,
    lagged: Arc<AtomicBool>,
    dropped_events: Arc<AtomicU64>,
}

impl SharedEventReceiver {
    /// True when the account retired, including callbacks already queued by a binding.
    pub fn is_retired(&self) -> bool {
        self.lifetime.retired()
    }

    pub fn new(
        rx: mpsc::Receiver<Arc<RawSdkEvent>>,
        filter: EventFilter,
        lagged: Arc<AtomicBool>,
        dropped_events: Arc<AtomicU64>,
    ) -> Self {
        Self {
            lifetime: SessionLifetime::default(),
            rx,
            filter,
            lagged,
            dropped_events,
        }
    }

    pub(crate) fn with_lifetime(mut self, lifetime: SessionLifetime) -> Self {
        self.lifetime = lifetime;
        self
    }

    pub fn filter(&self) -> &EventFilter {
        &self.filter
    }

    pub async fn recv(&mut self) -> Result<Arc<RawSdkEvent>, EventReceiveError> {
        if self.lifetime.retired() {
            return Err(EventReceiveError::Closed);
        }
        if let Some(event) = self.take_resync_event() {
            return Ok(event);
        }
        self.lifetime
            .until_retired(self.rx.recv())
            .await
            .flatten()
            .ok_or(EventReceiveError::Closed)
    }

    pub fn try_recv(&mut self) -> Result<Arc<RawSdkEvent>, mpsc::error::TryRecvError> {
        if self.lifetime.retired() {
            return Err(mpsc::error::TryRecvError::Disconnected);
        }
        if let Some(event) = self.take_resync_event() {
            return Ok(event);
        }
        self.rx.try_recv()
    }

    fn take_resync_event(&self) -> Option<Arc<RawSdkEvent>> {
        if !self.lagged.swap(false, Ordering::AcqRel) {
            return None;
        }
        let dropped_events = self.dropped_events.swap(0, Ordering::AcqRel).max(1);
        Some(Arc::new(RawSdkEvent::from_event(SdkEvent::Sync(
            SyncNotify::ResyncNeeded {
                scope: "global".to_string(),
                reason: "event_queue_lagged".to_string(),
                dropped_events,
            },
        ))))
    }
}
