use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use tracing::warn;

use super::EventRoute;
use crate::events::port::{FnAny, SessionLifetime};
use crate::events::types::SdkEvent;
#[cfg(target_arch = "wasm32")]
use crate::runtime::executor::delay;
#[cfg(target_arch = "wasm32")]
use crate::runtime::executor::spawn_background;
#[cfg(target_arch = "wasm32")]
use std::time::Duration;

const CALLBACK_DISPATCH_CAPACITY: usize = 8192;
const REPLAY_DISPATCH_CAPACITY: usize = 1024;
const REPLAY_DELAY_MS: u64 = 10;
#[cfg(not(target_arch = "wasm32"))]
type CallbackJob = Box<dyn FnOnce() + Send>;

#[cfg(not(target_arch = "wasm32"))]
type ReplayJob = (SessionLifetime, CallbackJob);

/// Single long-lived event dispatch thread sender.
///
/// Replaces per-publish thread spawning with a bounded FIFO queue. Callback
/// invocation order follows publish order and callback panics are contained per job.
#[cfg(not(target_arch = "wasm32"))]
fn event_dispatch_sender() -> &'static std::sync::mpsc::SyncSender<CallbackJob> {
    use std::sync::OnceLock;
    static DISPATCH: OnceLock<std::sync::mpsc::SyncSender<CallbackJob>> = OnceLock::new();
    DISPATCH.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<CallbackJob>(CALLBACK_DISPATCH_CAPACITY);
        if let Err(error) = std::thread::Builder::new()
            .name("flare-sdk-event-dispatch".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            })
        {
            warn!(%error, "failed to spawn flare-sdk-event-dispatch thread");
        }
        tx
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_callback(lifetime: &SessionLifetime, f: impl FnOnce() + Send + 'static) {
    let job = Box::new(move || {
        if catch_unwind(AssertUnwindSafe(f)).is_err() {
            warn!("EventBus callback panicked; continuing");
        }
    });
    enqueue_callback(event_dispatch_sender(), lifetime, job);
}

/// The dispatch queue is process-wide, but loss belongs to the originating session.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn enqueue_callback(
    sender: &std::sync::mpsc::SyncSender<CallbackJob>,
    lifetime: &SessionLifetime,
    job: CallbackJob,
) {
    match sender.try_send(job) {
        Ok(()) => {}
        Err(std::sync::mpsc::TrySendError::Full(_)) => {
            let dropped = lifetime.callback_dropped();
            if dropped == 1 || dropped.is_multiple_of(1024) {
                warn!(
                    session_dropped = dropped,
                    "EventBus callback dispatch queue full; callback dropped"
                );
            }
        }
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
            lifetime.callback_dropped();
            warn!("EventBus dispatch thread unavailable; callback dropped");
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn spawn_callback(_lifetime: &SessionLifetime, f: impl FnOnce() + 'static) {
    spawn_background(async move {
        if catch_unwind(AssertUnwindSafe(f)).is_err() {
            warn!("EventBus callback panicked; continuing");
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn replay_after_dispatch_window(
    lifetime: &SessionLifetime,
    f: impl FnOnce() + Send + 'static,
) {
    match replay_dispatch_sender().try_send((lifetime.clone(), Box::new(f))) {
        Ok(()) => {}
        Err(std::sync::mpsc::TrySendError::Full(_)) => {
            let dropped = lifetime.replay_dropped();
            if dropped == 1 || dropped.is_multiple_of(1024) {
                warn!(
                    session_dropped = dropped,
                    "EventBus replay dispatch queue full; replay callback dropped"
                );
            }
        }
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
            warn!("EventBus replay dispatch thread unavailable; replay callback dropped");
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn replay_dispatch_sender() -> &'static std::sync::mpsc::SyncSender<ReplayJob> {
    use std::sync::OnceLock;
    static REPLAY: OnceLock<std::sync::mpsc::SyncSender<ReplayJob>> = OnceLock::new();
    REPLAY.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<ReplayJob>(REPLAY_DISPATCH_CAPACITY);
        if let Err(error) = std::thread::Builder::new()
            .name("flare-sdk-event-replay".into())
            .spawn(move || {
                while let Ok((lifetime, first)) = rx.recv() {
                    std::thread::sleep(std::time::Duration::from_millis(REPLAY_DELAY_MS));
                    spawn_callback(&lifetime, first);
                    while let Ok((lifetime, job)) = rx.try_recv() {
                        spawn_callback(&lifetime, job);
                    }
                }
            })
        {
            warn!(%error, "failed to spawn flare-sdk-event-replay thread");
        }
        tx
    })
}

#[cfg(target_arch = "wasm32")]
pub(super) fn replay_after_dispatch_window(
    _lifetime: &SessionLifetime,
    f: impl FnOnce() + 'static,
) {
    spawn_background(async move {
        delay(Duration::from_millis(REPLAY_DELAY_MS)).await;
        if catch_unwind(AssertUnwindSafe(f)).is_err() {
            warn!("EventBus callback panicked; continuing");
        }
    });
}

pub(super) trait RecoverableRwLock<T> {
    fn safe_read(&self, name: &'static str) -> RwLockReadGuard<'_, T>;
    fn safe_write(&self, name: &'static str) -> RwLockWriteGuard<'_, T>;
}

impl<T> RecoverableRwLock<T> for RwLock<T> {
    fn safe_read(&self, name: &'static str) -> RwLockReadGuard<'_, T> {
        match self.read() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    lock = name,
                    "EventBus lock poisoned; recovering read access"
                );
                poisoned.into_inner()
            }
        }
    }

    fn safe_write(&self, name: &'static str) -> RwLockWriteGuard<'_, T> {
        match self.write() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    lock = name,
                    "EventBus lock poisoned; recovering write access"
                );
                poisoned.into_inner()
            }
        }
    }
}

fn callback_snapshot<T: Clone>(callbacks: &Arc<RwLock<Vec<T>>>) -> Vec<T> {
    callbacks.safe_read("event_bus").clone()
}

pub(super) fn dispatch_callbacks<T, F>(
    lifetime: &SessionLifetime,
    callbacks: &Arc<RwLock<Vec<T>>>,
    invoke: F,
) -> usize
where
    T: Clone + Send + 'static,
    F: Fn(&T) + Send + 'static,
{
    let callbacks = callback_snapshot(callbacks);
    let count = callbacks.len();
    if callbacks.is_empty() {
        return 0;
    }

    let callback_lifetime = lifetime.clone();
    spawn_callback(lifetime, move || {
        for callback in callbacks {
            if callback_lifetime.retired() {
                break;
            }
            invoke(&callback);
        }
    });
    count
}

pub(super) fn dispatch_callbacks_with<T, P, M, F>(
    lifetime: &SessionLifetime,
    callbacks: &Arc<RwLock<Vec<T>>>,
    make_payload: M,
    invoke: F,
) -> usize
where
    T: Clone + Send + 'static,
    P: Send + 'static,
    M: FnOnce() -> P,
    F: Fn(&T, &P) + Send + 'static,
{
    let callbacks = callback_snapshot(callbacks);
    let count = callbacks.len();
    if callbacks.is_empty() {
        return 0;
    }

    let payload = make_payload();
    let callback_lifetime = lifetime.clone();
    spawn_callback(lifetime, move || {
        for callback in callbacks {
            if callback_lifetime.retired() {
                break;
            }
            invoke(&callback, &payload);
        }
    });
    count
}

pub(super) fn dispatch_any_callbacks(
    lifetime: &SessionLifetime,
    callbacks: &Arc<RwLock<Vec<FnAny>>>,
    event: SdkEvent,
) -> usize {
    let callbacks = callback_snapshot(callbacks);
    let count = callbacks.len();
    if callbacks.is_empty() {
        return 0;
    }

    let event = Arc::new(event);
    let callback_lifetime = lifetime.clone();
    spawn_callback(lifetime, move || {
        for callback in callbacks {
            if callback_lifetime.retired() {
                break;
            }
            callback(Arc::clone(&event));
        }
    });
    count
}

pub(super) fn dispatch_route_callbacks(
    lifetime: &SessionLifetime,
    routes: &Arc<RwLock<Vec<EventRoute>>>,
    event: &SdkEvent,
) -> usize {
    let callbacks = {
        let routes = routes.safe_read("event_bus");
        routes
            .iter()
            .filter(|route| route.filter.matches(event))
            .map(|route| route.callback.clone())
            .collect::<Vec<_>>()
    };
    let count = callbacks.len();
    if callbacks.is_empty() {
        return 0;
    }

    let event = Arc::new(event.clone());
    let callback_lifetime = lifetime.clone();
    spawn_callback(lifetime, move || {
        for callback in callbacks {
            if callback_lifetime.retired() {
                break;
            }
            callback(Arc::clone(&event));
        }
    });
    count
}
