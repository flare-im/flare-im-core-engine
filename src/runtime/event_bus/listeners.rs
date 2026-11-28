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

    pub(super) fn register_callback(&self, callback: Callback) -> Subscription {
        match callback {
            Callback::ConnectionStatus(f) => self.on_connection_status(f),
            Callback::SyncStateChanged(f) => self.on_sync_state_changed(f),
            Callback::Message(f) => self.callback_subscription(
                &self.on_message,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::MessageBatch(f) => self.callback_subscription(
                &self.on_message_batch,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::SendAck(f) => self.callback_subscription(
                &self.on_send_ack,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::SendFailed(f) => self.callback_subscription(
                &self.on_send_failed,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::Recalled(f) => self.callback_subscription(
                &self.on_recalled,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::Typing(f) => {
                self.callback_subscription(&self.on_typing, &self.typed_callback_count, f, same_arc)
            }
            Callback::TypingAggregate(f) => self.callback_subscription(
                &self.on_typing_aggregate,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::ReadReceipt(f) => self.callback_subscription(
                &self.on_read_receipt,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::ConversationSynced(f) => self.callback_subscription(
                &self.on_conversation_synced,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::ConversationCreated(f) => self.callback_subscription(
                &self.on_conversation_created,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::ConversationUpdated(f) => self.callback_subscription(
                &self.on_conversation_updated,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::ConversationUnreadCountChanged(f) => self.callback_subscription(
                &self.on_conversation_unread_count_changed,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::ConversationDeleted(f) => self.callback_subscription(
                &self.on_conversation_deleted,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::Extension(f) => self.callback_subscription(
                &self.on_extension,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::Notification(f) => self.callback_subscription(
                &self.on_notification,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::SyncStarted(f) => self.callback_subscription(
                &self.on_sync_started,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::SyncFinished(f) => self.on_sync_finished(f),
            Callback::SyncFailed(f) => self.callback_subscription(
                &self.on_sync_failed,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::SyncProgress(f) => self.callback_subscription(
                &self.on_sync_progress,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
            Callback::SyncTaskCompleted(f) => self.callback_subscription(
                &self.on_sync_task_completed,
                &self.typed_callback_count,
                f,
                same_arc,
            ),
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
