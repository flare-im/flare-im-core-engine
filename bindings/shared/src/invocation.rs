//! Cooperative cancellation at the binding boundary. Cancellation ends the local
//! waiter; it does not undo a remote write or authorize replaying it.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Default)]
struct State {
    next: u64,
    pending: HashMap<u64, (bool, watch::Sender<bool>)>,
}

#[derive(Clone, Default)]
pub struct InvocationRegistry(Arc<Mutex<State>>);

pub struct Invocation {
    registry: InvocationRegistry,
    id: u64,
    cancel: watch::Receiver<bool>,
    cancellable: bool,
}

impl InvocationRegistry {
    pub fn begin(&self, slots: &crate::ExtensionSlots, operation: &str) -> Invocation {
        // Lifecycle operations temporarily own the engine. Dropping their future
        // could orphan it; they must settle before any new lifecycle is admitted.
        let cancellable = !operation.starts_with("sdk.")
            && !operation.starts_with("connection.")
            && !crate::is_extension_lifecycle_operation(slots, operation);
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.next += 1;
        let id = state.next;
        let (tx, rx) = watch::channel(false);
        state.pending.insert(id, (cancellable, tx));
        Invocation {
            registry: self.clone(),
            id,
            cancel: rx,
            cancellable,
        }
    }

    pub fn cancel_pending(&self) -> bool {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut all_cancellable = true;
        for (cancellable, sender) in state.pending.values() {
            if *cancellable {
                sender.send_replace(true);
            } else {
                all_cancellable = false;
            }
        }
        all_cancellable
    }
}

impl Invocation {
    pub fn is_cancellable(&self) -> bool {
        self.cancellable
    }

    pub async fn cancelled(&mut self) {
        loop {
            if *self.cancel.borrow_and_update() {
                return;
            }
            if self.cancel.changed().await.is_err() {
                return;
            }
        }
    }
}

impl Drop for Invocation {
    fn drop(&mut self) {
        self.registry
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_is_scoped_and_does_not_poison_following_calls() {
        let slots = crate::ExtensionSlots::default();
        let a = InvocationRegistry::default();
        let b = InvocationRegistry::default();
        let mut first = a.begin(&slots, "message.search_by_query");
        let other = b.begin(&slots, "message.search_by_query");
        assert!(a.cancel_pending());
        first.cancelled().await;
        assert!(!*other.cancel.borrow());
        drop(first);
        assert!(!*a.begin(&slots, "message.search_by_query").cancel.borrow());
    }

    #[tokio::test]
    async fn lifecycle_is_not_cancelled_while_it_owns_the_engine() {
        let slots = crate::ExtensionSlots::default();
        let registry = InvocationRegistry::default();
        let lifecycle = registry.begin(&slots, "sdk.connect");
        let mut query = registry.begin(&slots, "message.search_by_query");
        assert!(!registry.cancel_pending());
        query.cancelled().await;
        assert!(!*lifecycle.cancel.borrow());
    }

    struct SignIn;

    #[async_trait::async_trait]
    impl crate::ExtensionDispatcher for SignIn {
        async fn dispatch(
            &self,
            _call: crate::ExtensionCall<'_>,
        ) -> flare_im_core_engine::Result<flare_im_core_engine::serde_json::Value> {
            Ok(Default::default())
        }
        fn is_lifecycle(&self, operation: &str) -> bool {
            operation == "invocation-test.auth.sign_in"
        }
    }

    /// An extension's session-owning operations settle like `sdk.*`; its others cancel.
    #[test]
    fn extension_lifecycle_operations_are_not_cancellable() {
        let slots = crate::ExtensionSlots::default();
        crate::register_extension_dispatcher(&slots, "invocation-test", Arc::new(SignIn)).unwrap();
        let registry = InvocationRegistry::default();
        assert!(
            !registry
                .begin(&slots, "invocation-test.auth.sign_in")
                .is_cancellable()
        );
        assert!(
            registry
                .begin(&slots, "invocation-test.item.get")
                .is_cancellable()
        );
        let empty = crate::ExtensionSlots::default();
        assert!(
            registry
                .begin(&empty, "invocation-test.auth.sign_in")
                .is_cancellable()
        );
    }
}
