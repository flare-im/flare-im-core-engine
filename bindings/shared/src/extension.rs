//! Extension dispatch: a pack linked into the same native library, WASM module or Tauri app
//! answers the operations under its own namespace through the Core binding entry points
//! (`flare_sdk_invoke_json`, the WASM handle's `invoke`, Tauri `sdk_invoke_json`), on the same
//! handle and with the same error, cancellation and number rules as Core operations.
//!
//! Core operations are never routed here: a namespace that overlaps a Core operation family
//! cannot be registered.

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use flare_im_core_engine::client::{ExtensionSlots, IMClient};
use flare_im_core_engine::serde_json::Value;
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};

use crate::BindingResponse;

/// An extension's opaque, in-process snapshot of the submitting session.
pub type ExtensionSessionScope = Box<dyn Any + Send + Sync>;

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
    /// The scope captured at host submission, before the invocation can wait.
    pub session_scope: Option<ExtensionSessionScope>,
}

/// Answers the operations of one namespace. The returned JSON travels to the host as is
/// (`null` as a unit result); an error travels as the binding's structured error
/// ([`crate::sdk_error_details`]), so extensions report failures as [`CoreSdkError`]s with a
/// code, never as text inside a success. On wasm32 the futures need not be `Send` (one thread).
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait ExtensionDispatcher: Send + Sync {
    async fn dispatch(&self, call: ExtensionCall<'_>) -> Result<Value>;

    /// Called synchronously on submission. Retain only the local scope needed to reject stale work.
    fn capture_session_scope(
        &self,
        _extensions: &ExtensionSlots,
        _operation: &str,
    ) -> Result<Option<ExtensionSessionScope>> {
        Ok(None)
    }

    /// Operations that own the session while they run (signing in or out). Like Core's `sdk.*`
    /// they settle instead of being cancelled when the handle is released or the session
    /// changes; every other operation is cancellable.
    fn is_lifecycle(&self, operation: &str) -> bool {
        let _ = operation;
        false
    }
}

#[derive(Default)]
struct Dispatchers(RwLock<HashMap<String, Arc<dyn ExtensionDispatcher>>>);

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

/// Registers `dispatcher` for `<namespace>.*` on this client's slots. An invalid namespace,
/// an overlap with a Core operation family or an overlap on these slots fails with
/// `INVALID_PARAMETER`.
pub fn register_extension_dispatcher(
    slots: &ExtensionSlots,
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
    let dispatchers = slots.get_or_insert_with(Dispatchers::default);
    let mut registered = dispatchers
        .0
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
pub fn unregister_extension_dispatcher(slots: &ExtensionSlots, namespace: &str) -> bool {
    let Some(dispatchers) = slots.get::<Dispatchers>() else {
        return false;
    };
    let removed = dispatchers
        .0
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(namespace);
    removed.is_some()
}

/// The dispatcher whose namespace owns `operation`.
pub fn extension_dispatcher_for(
    slots: &ExtensionSlots,
    operation: &str,
) -> Option<Arc<dyn ExtensionDispatcher>> {
    slots
        .get::<Dispatchers>()?
        .0
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(namespace, _)| under(operation, namespace))
        .map(|(_, dispatcher)| dispatcher.clone())
}

/// The `params` key and `details_json` field for a namespace absent from the caller's instance
/// ([`extension_unavailable`]).
pub const UNAVAILABLE_EXTENSION_PARAM: &str = "unavailableExtension";

/// The error for an unhandled extension operation on the caller's instance
/// (`OPERATION_NOT_SUPPORTED` with `unavailableExtension` = the namespace).
/// Returns `None` for Core operation families.
pub fn extension_unavailable(operation: &str) -> Option<CoreSdkError> {
    let namespace = operation
        .split('.')
        .next()
        .filter(|segment| valid_namespace(segment))?;
    if is_core_family(namespace) {
        return None;
    }
    let mut error = CoreSdkError::localized(
        ErrorCode::OperationNotSupported,
        "sdk.extension.unavailable",
    );
    if let CoreSdkError::Localized {
        details, params, ..
    } = &mut error
    {
        *details = Some(format!("no extension answers {operation} on this instance"));
        *params = Some(HashMap::from([(
            UNAVAILABLE_EXTENSION_PARAM.to_owned(),
            namespace.to_owned(),
        )]));
    }
    Some(error)
}

/// Whether `operation` is an extension operation that owns the session while it runs
/// ([`ExtensionDispatcher::is_lifecycle`]).
pub fn is_extension_lifecycle_operation(slots: &ExtensionSlots, operation: &str) -> bool {
    extension_dispatcher_for(slots, operation)
        .is_some_and(|dispatcher| dispatcher.is_lifecycle(operation))
}

pub(crate) async fn dispatch(
    dispatcher: Arc<dyn ExtensionDispatcher>,
    session_scope: Option<ExtensionSessionScope>,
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
            session_scope,
        })
        .await?;
    Ok(match value {
        Value::Null => BindingResponse::unit(),
        value => BindingResponse::json(value),
    })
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
    fn namespaces_must_be_valid_and_disjoint_within_each_instance() {
        let first = ExtensionSlots::default();
        let second = ExtensionSlots::default();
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
                register_extension_dispatcher(&first, bad, Arc::new(Echo)).is_err(),
                "{bad:?} must be refused"
            );
        }
        register_extension_dispatcher(&first, "shared-test-a", Arc::new(Echo)).unwrap();
        assert!(register_extension_dispatcher(&first, "shared-test-a", Arc::new(Echo)).is_err());
        assert!(
            register_extension_dispatcher(&first, "shared-test-a.inner", Arc::new(Echo)).is_err()
        );
        assert!(extension_dispatcher_for(&second, "shared-test-a.item.get").is_none());
        register_extension_dispatcher(&second, "shared-test-a", Arc::new(Echo)).unwrap();
        assert!(extension_dispatcher_for(&first, "shared-test-a.item.get").is_some());
        assert!(extension_dispatcher_for(&first, "shared-test-a").is_none());
        assert!(extension_dispatcher_for(&first, "shared-test-ab.item.get").is_none());
        assert!(is_extension_lifecycle_operation(
            &first,
            "shared-test-a.auth.sign_in"
        ));
        assert!(!is_extension_lifecycle_operation(
            &first,
            "shared-test-a.item.get"
        ));
        assert!(unregister_extension_dispatcher(&first, "shared-test-a"));
        assert!(extension_dispatcher_for(&first, "shared-test-a.item.get").is_none());
        assert!(extension_dispatcher_for(&second, "shared-test-a.item.get").is_some());
    }
}
