use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use crate::events::port::{
    Callback, FnConnectionStatus, FnSyncPhase, FnSyncStateChanged, Subscription,
};

use super::dispatch::{RecoverableRwLock, replay_after_dispatch_window};
use super::{DispatchBus, EventRoute, same_arc, same_event_route};

impl DispatchBus {
    fn callback_subscription<T, S>(
        &self,
        callbacks: &Arc<RwLock<Vec<T>>>,
        active_callbacks: &Arc<AtomicUsize>,
        callback: T,
        same: S,
    ) -> Subscription
    where
        T: Clone + Send + Sync + 'static,
        S: Fn(&T, &T) -> bool + Send + Sync + 'static,
    {
        active_callbacks.fetch_add(1, Ordering::AcqRel);
        callbacks.safe_write("event_bus").push(callback.clone());
        let callbacks = callbacks.clone();
        let active_callbacks = active_callbacks.clone();
        Subscription::new(move || {
            callbacks
                .safe_write("event_bus")
                .retain(|stored| !same(stored, &callback));
            active_callbacks.fetch_sub(1, Ordering::AcqRel);
        })
    }

    fn on_connection_status(&self, f: FnConnectionStatus) -> Subscription {
        let invoked = Arc::new(AtomicBool::new(false));
        let callback = {
            let f = f.clone();
            let invoked = invoked.clone();
            Arc::new(move |status| {
                invoked.store(true, Ordering::Release);
                f(status);
            }) as FnConnectionStatus
        };
        let last = self.last_connection_status.safe_read("event_bus").clone();
        let subscription = self.callback_subscription(
            &self.on_connection_status,
            &self.typed_callback_count,
            callback,
            same_arc,
        );
        if let Some(status) = last {
            let lifetime = self.lifetime.clone();
            replay_after_dispatch_window(&self.lifetime, move || {
                if lifetime.retired() {
                    return;
                }
                if !invoked.load(Ordering::Acquire) {
                    f(status);
                }
            });
        }
        subscription
    }

    fn on_sync_state_changed(&self, f: FnSyncStateChanged) -> Subscription {
        let invoked = Arc::new(AtomicBool::new(false));
        let callback = {
            let f = f.clone();
            let invoked = invoked.clone();
            Arc::new(move |state| {
                invoked.store(true, Ordering::Release);
                f(state);
            }) as FnSyncStateChanged
        };
        let last = *self.last_sync_state.safe_read("event_bus");
        let subscription = self.callback_subscription(
            &self.on_sync_state_changed,
            &self.typed_callback_count,
            callback,
            same_arc,
        );
        if let Some(state) = last {
            let lifetime = self.lifetime.clone();
            replay_after_dispatch_window(&self.lifetime, move || {
                if lifetime.retired() {
                    return;
                }
                if !invoked.load(Ordering::Acquire) {
                    f(state);
                }
            });
        }
        subscription
    }

    fn on_sync_finished(&self, f: FnSyncPhase) -> Subscription {
        let invoked = Arc::new(AtomicBool::new(false));
        let callback = {
            let f = f.clone();
            let invoked = invoked.clone();
            Arc::new(move |phase| {
                invoked.store(true, Ordering::Release);
                f(phase);
            }) as FnSyncPhase
        };
        let last = self.last_sync_finished.safe_read("event_bus").clone();
        let subscription = self.callback_subscription(
            &self.on_sync_finished,
            &self.typed_callback_count,
            callback,
            same_arc,
        );
        if let Some(phase) = last {
            let lifetime = self.lifetime.clone();
            replay_after_dispatch_window(&self.lifetime, move || {
                if lifetime.retired() {
                    return;
                }
                if !invoked.load(Ordering::Acquire) {
                    f(phase);
                }
            });
        }
        subscription
    }

    fn typed_subscription<T: ?Sized + Send + Sync + 'static>(
        &self,
        callbacks: &Arc<RwLock<Vec<Arc<T>>>>,
        callback: Arc<T>,
    ) -> Subscription {
        self.callback_subscription(callbacks, &self.typed_callback_count, callback, same_arc)
    }

    pub(super) fn register_callback(&self, callback: Callback) -> Subscription {
        match callback {
            Callback::ConnectionStatus(f) => self.on_connection_status(f),
            Callback::SyncStateChanged(f) => self.on_sync_state_changed(f),
            Callback::Message(f) => self.typed_subscription(&self.on_message, f),
            Callback::MessageBatch(f) => self.typed_subscription(&self.on_message_batch, f),
            Callback::SendAck(f) => self.typed_subscription(&self.on_send_ack, f),
            Callback::SendFailed(f) => self.typed_subscription(&self.on_send_failed, f),
            Callback::Recalled(f) => self.typed_subscription(&self.on_recalled, f),
            Callback::Typing(f) => self.typed_subscription(&self.on_typing, f),
            Callback::TypingAggregate(f) => self.typed_subscription(&self.on_typing_aggregate, f),
            Callback::ReadReceipt(f) => self.typed_subscription(&self.on_read_receipt, f),
            Callback::ConversationSynced(f) => {
                self.typed_subscription(&self.on_conversation_synced, f)
            }
            Callback::ConversationCreated(f) => {
                self.typed_subscription(&self.on_conversation_created, f)
            }
            Callback::ConversationUpdated(f) => {
                self.typed_subscription(&self.on_conversation_updated, f)
            }
            Callback::ConversationUnreadCountChanged(f) => {
                self.typed_subscription(&self.on_conversation_unread_count_changed, f)
            }
            Callback::ConversationDeleted(f) => {
                self.typed_subscription(&self.on_conversation_deleted, f)
            }
            Callback::Extension(f) => self.typed_subscription(&self.on_extension, f),
            Callback::Notification(f) => self.typed_subscription(&self.on_notification, f),
            Callback::SyncStarted(f) => self.typed_subscription(&self.on_sync_started, f),
            Callback::SyncFinished(f) => self.on_sync_finished(f),
            Callback::SyncFailed(f) => self.typed_subscription(&self.on_sync_failed, f),
            Callback::SyncProgress(f) => self.typed_subscription(&self.on_sync_progress, f),
            Callback::SyncTaskCompleted(f) => {
                self.typed_subscription(&self.on_sync_task_completed, f)
            }
            Callback::Filter(filter, callback) => self.callback_subscription(
                &self.routes,
                &self.route_callback_count,
                EventRoute { filter, callback },
                same_event_route,
            ),
            Callback::Any(f) => {
                self.callback_subscription(&self.on_any, &self.any_callback_count, f, same_arc)
            }
        }
    }
}
