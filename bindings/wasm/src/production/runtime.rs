//! Production browser runtime backed by real [`IMClient`] + WebSocket transport.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use flare_im_core_engine::client::lifecycle::LoginDbKind;
use flare_im_core_engine::event::SharedEventReceiver;
use flare_im_core_engine_bindings_runtime::{
    SessionTaskSlot, binding_response_to_value, boundary_error_js, invoke_api_id_json, sdk_error_js,
};
use js_sys::Function;
use serde::Serialize;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use super::events::{clear_event_callback, forward_event_rx_to_js, set_event_callback};
use super::session::WasmSdkState;
use super::token_refresh::{WasmTokenRefresher, clear_refresh_callback, set_refresh_callback};
use crate::tokio_runtime;
use flare_im_core_engine_storage_indexeddb::{
    IndexedDbAccountStore, clear_storage_host, set_storage_host, storage_host_configured,
};

fn js_error(code: &str, operation: &str, error: impl ToString) -> JsValue {
    boundary_error_js(code, operation, &error.to_string())
}

/// An SDK failure as an `Error` carrying the structured error (`code`, `reason`,
/// `params`, `retryable`, `operation`).
fn map_sdk_err(operation: &str, error: flare_im_core_engine::CoreSdkError) -> JsValue {
    sdk_error_js(&error, Some(operation))
}

fn parse_request(request_json: &str) -> Result<Value, JsValue> {
    if request_json.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(request_json.as_bytes())
        .map_err(|error| js_error("invalidParameter", "parse", error))
}

fn spawn_event_bridge(rx: SharedEventReceiver, bridge: SessionTaskSlot, runtime_id: u64) {
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    if !bridge.replace_if(
        || !rx.is_retired(),
        move || {
            let _ = cancel_tx.send(());
        },
    ) {
        return;
    }
    tokio_runtime::spawn_detached(forward_event_rx_to_js(runtime_id, rx, cancel_rx));
}

#[wasm_bindgen]
pub struct FlareImWasmRuntime {
    state: Arc<WasmSdkState>,
}

#[wasm_bindgen(js_name = createWasmRuntime)]
pub fn create_wasm_runtime() -> FlareImWasmRuntime {
    FlareImWasmRuntime::new()
}

impl Default for FlareImWasmRuntime {
    fn default() -> Self {
        Self::new()
    }
}

/// The Rust side of the handle, for a downstream wasm crate that wraps it: the pack installs
/// its extension on the client and registers its dispatcher once
/// ([`flare_im_core_engine_bindings_runtime::register_extension_dispatcher`]); `invoke` then routes
/// the pack's namespace to it with these slots.
impl FlareImWasmRuntime {
    /// A handle over a client the pack prepared (`IMClient::new()` plus `add_extension`).
    pub fn with_client(client: flare_im_core_engine::client::IMClient) -> Self {
        Self {
            state: Arc::new(WasmSdkState::with_client(client)),
        }
    }

    pub fn client(&self) -> flare_im_core_engine::client::IMClient {
        self.state.client()
    }

    /// The extension state slots extension dispatchers receive for this handle.
    pub fn extensions(&self) -> flare_im_core_engine_bindings_runtime::ExtensionSlots {
        self.state.client().extension_slots()
    }
}

#[wasm_bindgen]
impl FlareImWasmRuntime {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            state: Arc::new(WasmSdkState::new()),
        }
    }

    #[wasm_bindgen(js_name = setEventCallback)]
    pub fn set_event_callback(&self, callback: Option<Function>) {
        set_event_callback(self.state.runtime_id, callback);
    }

    /// 页面托管令牌时装上续期函数：连接被网关按鉴权拒绝后核心调用 `callback()`，它返回新的连接令牌
    /// （字符串或 Promise），换不到返回 `null`；传 `undefined` 卸下。SDK 托管令牌（初始化配置里有
    /// `auth`，空对象也算）时不需要。
    #[wasm_bindgen(js_name = setConnectTokenRefresher)]
    pub fn set_connect_token_refresher(&self, callback: Option<Function>) -> js_sys::Promise {
        let runtime_id = self.state.runtime_id;
        let refresher = set_refresh_callback(runtime_id, callback).then(|| {
            Arc::new(WasmTokenRefresher::new(runtime_id))
                as Arc<dyn flare_im_core_engine::spi::ConnectTokenRefresher>
        });
        let client = self.state.client();
        future_to_promise(async move {
            tokio_runtime::run_sdk(async move {
                client.set_connect_token_refresher(refresher).await;
                Ok(JsValue::UNDEFINED)
            })
            .await
        })
    }

    /// Install the JS persistence host before `sdk.login`: one object with the
    /// methods `loadSnapshot`, `saveMessage`, `saveConversation`, `saveCursor`,
    /// `commitOutgoing`, `savePendingSend`, `deleteMessage`, `deleteConversation` and
    /// `deletePendingSend`. Throws `INVALID_PARAMETER` when one is missing.
    #[wasm_bindgen(js_name = setStorageHost)]
    pub fn set_storage_host(&self, host: JsValue) -> Result<(), JsValue> {
        let _ = self;
        set_storage_host(&host).map_err(|error| sdk_error_js(&error, Some("setStorageHost")))
    }

    #[wasm_bindgen(js_name = clearStorageHost)]
    pub fn clear_storage_host(&self) {
        let _ = self;
        clear_storage_host();
    }

    #[wasm_bindgen(js_name = storageHostConfigured)]
    pub fn storage_host_configured(&self) -> bool {
        let _ = self;
        storage_host_configured()
    }

    /// Sync export returning a JS Promise — avoids nested `block_on` inside wasm-bindgen `async fn`.
    #[wasm_bindgen]
    pub fn invoke(&self, operation: &str, request_json: &str) -> js_sys::Promise {
        let operation = operation.to_string();
        let request_json = request_json.to_string();
        let state = self.state.clone();
        let mut invocation = state.invocations.begin(&operation);
        let generation = state.client().session_generation_snapshot();
        let scoped = flare_im_core_engine_bindings_runtime::is_session_scoped_operation(&operation)
            || matches!(
                operation.as_str(),
                "sdk.connect" | "sdk.logout" | "sdk.uninit"
            );
        future_to_promise(async move {
            tokio_runtime::run_sdk(async move {
                if state.disposed.load(Ordering::Acquire) {
                    return Err(js_error("wasm.disposed", &operation, "runtime disposed"));
                }
                if scoped && state.client().session_generation_snapshot() != generation {
                    let error = flare_im_core_engine::CoreSdkError::localized(
                        flare_im_core_engine::ErrorCode::NotConnected,
                        "Session changed before operation started",
                    );
                    return Err(map_sdk_err(&operation, error));
                }
                tokio::select! {
                    biased;
                    _ = invocation.cancelled() => Err(js_error(
                        "wasm.operation_cancelled", &operation,
                        "Local operation cancelled; remote writes may already have committed",
                    )),
                    // Keep the dispatch future off the browser's Wasm stack when scheduling it.
                    result = Box::pin(invoke_impl(state, &operation, &request_json)) => result,
                }
            })
            .await
        })
    }

    #[wasm_bindgen(js_name = cancelPendingInvocations)]
    pub fn cancel_pending_invocations(&self) -> bool {
        self.state.invocations.cancel_pending()
    }

    pub fn dispose(&self) -> js_sys::Promise {
        self.state.disposed.store(true, Ordering::Release);
        clear_event_callback(self.state.runtime_id);
        clear_refresh_callback(self.state.runtime_id);
        self.state.clear_event_bridge();
        self.state.invocations.cancel_pending();
        self.state.client().extension_slots().clear();
        let state = self.state.clone();
        future_to_promise(async move {
            tokio_runtime::run_sdk(async move {
                state
                    .logout()
                    .await
                    .map_err(|e| map_sdk_err("sdk.dispose", e))?;
                Ok(JsValue::UNDEFINED)
            })
            .await
        })
    }
}

async fn invoke_impl(
    state: Arc<WasmSdkState>,
    operation: &str,
    request_json: &str,
) -> Result<JsValue, JsValue> {
    let result = match operation {
        "sdk.create" => Ok(json!({ "handle": 1 })),
        "sdk.init" => {
            let request = parse_request(request_json)?;
            let (environment, sdk_config) =
                flare_im_core_engine_bindings_runtime::dispatch_support::init_request(&request)
                    .map_err(|e| map_sdk_err(operation, e))?;
            state
                .set_config(environment, sdk_config)
                .await
                .map_err(|e| map_sdk_err(operation, e))?;
            Ok(Value::Null)
        }
        "sdk.login" => {
            let request = parse_request(request_json)?;
            let user_id = request
                .get("userId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| js_error("invalidParameter", operation, "userId is required"))?
                .to_string();
            let token = request
                .get("token")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_default();
            let token = if token.trim().is_empty() {
                None
            } else {
                Some(token.as_str())
            };
            let client = state.client();
            let event_bridge = state.event_bridge();
            let runtime_id = state.runtime_id;
            client
                .login(
                    &user_id,
                    token,
                    LoginDbKind::Open(Arc::new(IndexedDbAccountStore)),
                    move |bus, _| {
                        let rx = bus.subscribe_shared_raw();
                        spawn_event_bridge(rx, event_bridge, runtime_id);
                    },
                )
                .await
                .map_err(|err| map_sdk_err(operation, err))?;
            Ok(Value::Null)
        }
        "sdk.prepare" => {
            let request = parse_request(request_json)?;
            let user_id = request
                .get("userId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| js_error("invalidParameter", operation, "userId is required"))?
                .to_string();
            let client = state.client();
            let event_bridge = state.event_bridge();
            let rx = client
                .prepare_with_event_receiver(
                    &user_id,
                    LoginDbKind::Open(Arc::new(IndexedDbAccountStore)),
                )
                .await
                .map_err(|e| map_sdk_err(operation, e))?;
            spawn_event_bridge(rx, event_bridge, state.runtime_id);
            Ok(Value::Null)
        }
        "sdk.connect" => {
            let request = parse_request(request_json)?;
            let user_id = request
                .get("userId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| js_error("invalidParameter", operation, "userId is required"))?
                .to_string();
            let token = request
                .get("token")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_default();
            let token = if token.trim().is_empty() {
                None
            } else {
                Some(token.as_str())
            };
            let client = state.client();
            client
                .connect(&user_id, token)
                .await
                .map_err(|e| map_sdk_err(operation, e))?;
            Ok(Value::Null)
        }
        "sdk.logout" => {
            state
                .logout()
                .await
                .map_err(|e| map_sdk_err(operation, e))?;
            Ok(Value::Null)
        }
        "sdk.uninit" => {
            state
                .client()
                .uninit()
                .await
                .map_err(|e| map_sdk_err(operation, e))?;
            Ok(Value::Null)
        }
        "sdk.dispose" | "sdk.hard_reset" => {
            clear_event_callback(state.runtime_id);
            state.clear_event_bridge();
            let _ = state.client().logout().await;
            Ok(Value::Null)
        }
        "event.subscribe" => Ok(json!({ "id": 1 })),
        "event.unsubscribe" | "event.unsubscribe_all" => Ok(Value::Null),
        operation => invoke_api_id_json(&*state, operation, request_json)
            .await
            .map(binding_response_to_value)
            .map_err(|e| map_sdk_err(operation, e)),
    }?;

    result
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| js_error("wasm.serialize_failed", operation, error))
}
