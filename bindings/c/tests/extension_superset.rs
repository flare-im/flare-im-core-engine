//! An extension pack links this crate as an rlib: its operations run through the Core
//! `flare_sdk_invoke_json` symbol on a Core handle, with its state in that handle's slots and
//! its install on the handle's client. The Core symbols are declared here as a C host (or the
//! pack's own cdylib) sees them, so the test also proves they link from the rlib.

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use flare_im_core_engine::serde_json::{self, Value, json};
use flare_im_core_engine::spi::{ExtensionRegistry, SdkExtension};
use flare_im_core_engine::{CoreSdkError, ErrorCode, IMClient};
use flare_im_core_sdk_ffi::{
    ExtensionCall, ExtensionDispatcher, FlareError as CError, FlareHandle, FlareString,
    instance_client, instance_extensions, register_extension_dispatcher,
    register_external_instance,
};

unsafe extern "C" {
    fn flare_sdk_invoke_json(
        handle: FlareHandle,
        api_id: *const c_char,
        params_json: *const c_char,
        context: *mut c_void,
        callback: extern "C" fn(*mut c_void, *const CError, FlareString),
    ) -> i32;
    fn flare_sdk_create() -> FlareHandle;
    fn flare_sdk_hard_reset();
    fn flare_sdk_release(handle: FlareHandle);
    fn flare_string_free(s: FlareString);
    fn flare_error_heap_free(error: *mut CError);
}

static HANDLES: Mutex<()> = Mutex::new(());

type Reply = Result<String, (i32, String)>;

fn text(s: &FlareString) -> String {
    if s.ptr.is_null() {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(s.ptr as *const u8, s.len) };
    String::from_utf8_lossy(bytes).into_owned()
}

extern "C" fn collect(context: *mut c_void, error: *const CError, result: FlareString) {
    let sender = unsafe { &*(context as *const mpsc::Sender<Reply>) };
    let reply = if error.is_null() {
        Ok(text(&result))
    } else {
        let error = unsafe { &*error };
        Err((error.code, text(&error.details_json)))
    };
    unsafe {
        flare_string_free(result);
        if !error.is_null() {
            flare_error_heap_free(error as *mut CError);
        }
    }
    let _ = sender.send(reply);
}

fn invoke(handle: FlareHandle, op: &str, body: &str) -> Reply {
    let (tx, rx) = mpsc::channel();
    let tx = Box::new(tx);
    let op = CString::new(op).unwrap();
    let body = CString::new(body).unwrap();
    let code = unsafe {
        flare_sdk_invoke_json(
            handle,
            op.as_ptr(),
            body.as_ptr(),
            &*tx as *const _ as *mut c_void,
            collect,
        )
    };
    assert_eq!(code, 0);
    rx.recv_timeout(std::time::Duration::from_secs(10))
        .expect("callback")
}

/// The pack's per-handle state.
struct PackState {
    calls: AtomicUsize,
}

struct Pack(&'static str);

#[async_trait]
impl ExtensionDispatcher for Pack {
    async fn dispatch(&self, call: ExtensionCall<'_>) -> flare_im_core_engine::Result<Value> {
        let state = call.extensions.get_or_insert_with(|| PackState {
            calls: AtomicUsize::new(0),
        });
        let calls = state.calls.fetch_add(1, Ordering::SeqCst) + 1;
        match call.operation {
            "c-superset.item.get" => Ok(json!({
                "id": call.request["id"],
                "calls": calls,
                "connected": call.client.is_connected().await,
                "dispatcher": self.0,
            })),
            _ => Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "unknown item operation",
            )),
        }
    }
}

struct PackExtension;

impl SdkExtension for PackExtension {
    fn namespace(&self) -> &str {
        "c-superset"
    }

    fn install(&self, _registry: &mut ExtensionRegistry) -> flare_im_core_engine::Result<()> {
        Ok(())
    }
}

#[test]
fn a_linked_pack_answers_its_namespace_on_a_core_handle() {
    let _handles = HANDLES.lock().unwrap();
    let client = IMClient::new();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime
        .block_on(client.add_extension(PackExtension))
        .unwrap();
    register_extension_dispatcher(
        &client.extension_slots(),
        "c-superset",
        Arc::new(Pack("first")),
    )
    .unwrap();
    let handle = register_external_instance(client);
    assert_ne!(handle, 0);
    assert!(instance_client(handle).is_some());

    let first: Value =
        serde_json::from_str(&invoke(handle, "c-superset.item.get", r#"{"id":"i1"}"#).unwrap())
            .unwrap();
    assert_eq!(
        first,
        json!({"id": "i1", "calls": 1, "connected": false, "dispatcher": "first"})
    );
    let second: Value =
        serde_json::from_str(&invoke(handle, "c-superset.item.get", "{}").unwrap()).unwrap();
    assert_eq!(second["calls"], 2, "state lives in the handle's slots");
    let slots = instance_extensions(handle).unwrap();
    assert!(slots.get::<PackState>().is_some());

    // The pack's errors keep the binding's structured form.
    let (code, details) = invoke(handle, "c-superset.item.drop", "{}").unwrap_err();
    assert_ne!(code, 0);
    let details: Value = serde_json::from_str(&details).unwrap();
    assert_eq!(details["code"], "INVALID_PARAMETER");
    // Core operations on the same handle are untouched.
    let status: Value =
        serde_json::from_str(&invoke(handle, "connection.get_status", "{}").unwrap()).unwrap();
    assert_eq!(status["phase"], "idle");

    let peer_client = IMClient::new();
    register_extension_dispatcher(
        &peer_client.extension_slots(),
        "c-superset",
        Arc::new(Pack("peer")),
    )
    .unwrap();
    let peer = register_external_instance(peer_client);
    assert_ne!(peer, 0);
    let pure = unsafe { flare_sdk_create() };
    let (_, details) = invoke(pure, "c-superset.item.get", "{}").unwrap_err();
    let details: Value = serde_json::from_str(&details).unwrap();
    assert_eq!(details["code"], "OPERATION_NOT_SUPPORTED");
    assert_eq!(details["unavailableExtension"], "c-superset");
    let peer_before: Value =
        serde_json::from_str(&invoke(peer, "c-superset.item.get", "{}").unwrap()).unwrap();
    assert_eq!(
        peer_before,
        json!({"id": null, "calls": 1, "connected": false, "dispatcher": "peer"})
    );

    unsafe { flare_sdk_release(handle) };
    assert!(
        slots.get::<PackState>().is_none(),
        "release drops the pack's state"
    );
    assert!(instance_extensions(handle).is_none());
    let peer_after: Value =
        serde_json::from_str(&invoke(peer, "c-superset.item.get", "{}").unwrap()).unwrap();
    assert_eq!(
        peer_after,
        json!({"id": null, "calls": 2, "connected": false, "dispatcher": "peer"})
    );
    unsafe {
        flare_sdk_release(peer);
        flare_sdk_release(pure);
    }
}

#[test]
fn hard_reset_retires_all_handles_and_allows_a_fresh_one() {
    let _handles = HANDLES.lock().unwrap();
    let first = unsafe { flare_sdk_create() };
    let second = unsafe { flare_sdk_create() };
    assert_ne!(first, second);
    for handle in [first, second] {
        assert!(instance_client(handle).is_some());
        instance_extensions(handle)
            .unwrap()
            .get_or_insert_with(|| PackState {
                calls: AtomicUsize::new(0),
            });
    }
    let first_slots = instance_extensions(first).unwrap();
    let second_slots = instance_extensions(second).unwrap();

    unsafe { flare_sdk_hard_reset() };
    for (handle, slots) in [(first, first_slots), (second, second_slots)] {
        assert!(instance_client(handle).is_none());
        assert!(instance_extensions(handle).is_none());
        assert!(slots.get::<PackState>().is_none());
    }

    let fresh = unsafe { flare_sdk_create() };
    assert_ne!(fresh, first);
    assert_ne!(fresh, second);
    let status: Value =
        serde_json::from_str(&invoke(fresh, "connection.get_status", "{}").unwrap()).unwrap();
    assert_eq!(status["phase"], "idle");
    unsafe { flare_sdk_release(fresh) };
}
