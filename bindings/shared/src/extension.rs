//! Extension dispatch: a pack linked into the same native library, WASM module or Tauri app
//! answers the operations under its own namespace through the Core binding entry points
//! (`flare_sdk_invoke_json`, the WASM handle's `invoke`, Tauri `sdk_invoke_json`), on the same
//! handle and with the same error, cancellation and number rules as Core operations.
//!
//! Core operations are never routed here: a namespace that overlaps a Core operation family
//! cannot be registered.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use async_trait::async_trait;
use flare_im_core_engine::client::IMClient;
use flare_im_core_engine::serde_json::Value;
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};

use crate::BindingResponse;

/// One call routed to an extension.
pub struct ExtensionCall<'a> {
    /// The handle's client: the one `IMClient` of the app.
    pub client: IMClient,
    /// The handle's extension state (see [`ExtensionSlots`]).
    pub extensions: &'a ExtensionSlots,
    /// The full operation id, `<namespace>.<module>.<action>`.
    pub operation: &'a str,
    /// The request JSON (`{}` when the host sent an empty body).
    pub request: Value,
}

/// Answers the operations of one namespace. The returned JSON travels to the host as is
/// (`null` as a unit result); an error travels as the binding's structured error
/// ([`crate::sdk_error_details`]), so extensions report failures as [`CoreSdkError`]s with a
/// code, never as text inside a success.
#[async_trait]
pub trait ExtensionDispatcher: Send + Sync {
    async fn dispatch(&self, call: ExtensionCall<'_>) -> Result<Value>;

    /// Operations that own the session while they run (signing in or out). Like Core's `sdk.*`
    /// they settle instead of being cancelled when the handle is released or the session
    /// changes; every other operation is cancellable.
    fn is_lifecycle(&self, operation: &str) -> bool {
        let _ = operation;
        false
    }
}

type Dispatchers = HashMap<String, Arc<dyn ExtensionDispatcher>>;

fn dispatchers() -> &'static RwLock<Dispatchers> {
    static DISPATCHERS: std::sync::OnceLock<RwLock<Dispatchers>> = std::sync::OnceLock::new();
    DISPATCHERS.get_or_init(Default::default)
}

/// Operation families the Core contract owns, beyond the first segments of its operation ids.
const CORE_FAMILIES: &[&str] = &[
    "sdk",
    "client",
    "connection",
    "event",
    "message",
    "message_builder",
    "conversation",
    "view",
    "media",
    "sync",
    "capability",
    "plugin",
    "notification",
    "user",
    "presence",
    "rtc",
    "rich_doc_v2",
];

fn is_core_family(segment: &str) -> bool {
    CORE_FAMILIES.contains(&segment)
        || crate::API_OPERATIONS
            .iter()
            .any(|operation| operation.id.split('.').next() == Some(segment))
}

fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= 128
        && namespace.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

fn under(operation: &str, namespace: &str) -> bool {
    operation
        .strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with('.'))
}

/// Routes the operations under `namespace` (`<namespace>.*`) to `dispatcher` for every handle
/// in this process. A pack registers once, before its first operation; registering a namespace
/// that is invalid, overlaps a Core operation family or overlaps another registered namespace
/// fails with `INVALID_PARAMETER`.
pub fn register_extension_dispatcher(
    namespace: &str,
    dispatcher: Arc<dyn ExtensionDispatcher>,
) -> Result<()> {
    let invalid = |reason: &str| {
        CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            format!("extension dispatcher {namespace}: {reason}"),
        )
    };
    if !valid_namespace(namespace) {
        return Err(invalid("invalid namespace"));
    }
    if namespace.split('.').next().is_some_and(is_core_family) {
        return Err(invalid("overlaps a Core operation family"));
    }
    let mut registered = dispatchers()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    if registered
        .keys()
        .any(|other| other == namespace || under(other, namespace) || under(namespace, other))
    {
        return Err(invalid("overlaps a registered namespace"));
    }
    registered.insert(namespace.to_owned(), dispatcher);
    Ok(())
}

/// Removes the dispatcher of `namespace`; true when one was registered. Calls already routed
/// to it finish.
pub fn unregister_extension_dispatcher(namespace: &str) -> bool {
    dispatchers()
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(namespace)
        .is_some()
}

/// The dispatcher whose namespace owns `operation`.
pub fn extension_dispatcher_for(operation: &str) -> Option<Arc<dyn ExtensionDispatcher>> {
    dispatchers()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(namespace, _)| under(operation, namespace))
        .map(|(_, dispatcher)| dispatcher.clone())
}

/// Whether `operation` is an extension operation that owns the session while it runs
/// ([`ExtensionDispatcher::is_lifecycle`]).
pub fn is_extension_lifecycle_operation(operation: &str) -> bool {
    extension_dispatcher_for(operation).is_some_and(|dispatcher| dispatcher.is_lifecycle(operation))
}

pub(crate) async fn dispatch(
    dispatcher: Arc<dyn ExtensionDispatcher>,
    client: IMClient,
    extensions: &ExtensionSlots,
    operation: &str,
    request_json: &str,
) -> Result<BindingResponse> {
    let request = if request_json.trim().is_empty() {
        Value::Object(Default::default())
    } else {
        crate::dispatch_support::dispatch_params_from_json(request_json)?
    };
    let value = dispatcher
        .dispatch(ExtensionCall {
            client,
            extensions,
            operation,
            request,
        })
        .await?;
    Ok(match value {
        Value::Null => BindingResponse::unit(),
        value => BindingResponse::json(value),
    })
}

/// Extension state attached to one handle, one value per type: the pack keeps its per-handle
/// state here (created on first use) instead of keeping a registry of its own. Cloning shares
/// the slots.
#[derive(Clone, Default)]
pub struct ExtensionSlots(Arc<Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>>);

impl ExtensionSlots {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<TypeId, Arc<dyn Any + Send + Sync>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores `value`, returning the value of the same type it replaced.
    pub fn insert<T: Any + Send + Sync>(&self, value: Arc<T>) -> Option<Arc<T>> {
        self.slots()
            .insert(TypeId::of::<T>(), value)
            .and_then(|old| old.downcast().ok())
    }

    pub fn get<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.slots()
            .get(&TypeId::of::<T>())
            .cloned()
            .and_then(|value| value.downcast().ok())
    }

    /// The stored `T`, created with `init` the first time.
    pub fn get_or_insert_with<T: Any + Send + Sync>(&self, init: impl FnOnce() -> T) -> Arc<T> {
        let mut slots = self.slots();
        let value = slots
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Arc::new(init()))
            .clone();
        drop(slots);
        value
            .downcast()
            .unwrap_or_else(|_| unreachable!("slot keyed by its own type"))
    }

    pub fn remove<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.slots()
            .remove(&TypeId::of::<T>())
            .and_then(|value| value.downcast().ok())
    }

    /// Drops every value, as when the handle is released.
    pub fn clear(&self) {
        self.slots().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    #[async_trait]
    impl ExtensionDispatcher for Echo {
        async fn dispatch(&self, call: ExtensionCall<'_>) -> Result<Value> {
            Ok(flare_im_core_engine::serde_json::json!({ "op": call.operation }))
        }

        fn is_lifecycle(&self, operation: &str) -> bool {
            operation.ends_with(".sign_in")
        }
    }

    #[test]
    fn namespaces_must_be_valid_and_disjoint_from_core_and_each_other() {
        for bad in [
            "",
            "a..b",
            "a b",
            "message",
            "message.ext",
            "sdk",
            "view.x",
            "rtc",
        ] {
            assert!(
                register_extension_dispatcher(bad, Arc::new(Echo)).is_err(),
                "{bad:?} must be refused"
            );
        }
        register_extension_dispatcher("shared-test-a", Arc::new(Echo)).unwrap();
        assert!(register_extension_dispatcher("shared-test-a", Arc::new(Echo)).is_err());
        assert!(register_extension_dispatcher("shared-test-a.inner", Arc::new(Echo)).is_err());
        assert!(extension_dispatcher_for("shared-test-a.item.get").is_some());
        assert!(extension_dispatcher_for("shared-test-a").is_none());
        assert!(extension_dispatcher_for("shared-test-ab.item.get").is_none());
        assert!(is_extension_lifecycle_operation(
            "shared-test-a.auth.sign_in"
        ));
        assert!(!is_extension_lifecycle_operation("shared-test-a.item.get"));
        assert!(unregister_extension_dispatcher("shared-test-a"));
        assert!(extension_dispatcher_for("shared-test-a.item.get").is_none());
    }

    #[test]
    fn slots_hold_one_value_per_type() {
        struct State(u32);
        let slots = ExtensionSlots::default();
        assert!(slots.get::<State>().is_none());
        assert_eq!(slots.get_or_insert_with(|| State(1)).0, 1);
        assert_eq!(slots.get_or_insert_with(|| State(2)).0, 1);
        let shared = slots.clone();
        assert_eq!(shared.insert(Arc::new(State(3))).map(|old| old.0), Some(1));
        assert_eq!(slots.get::<State>().map(|state| state.0), Some(3));
        assert_eq!(slots.remove::<State>().map(|state| state.0), Some(3));
        slots.insert(Arc::new(7_u8));
        slots.clear();
        assert!(shared.get::<u8>().is_none());
    }
}
