//! Production browser runtime backed by real [`IMClient`] + WebSocket transport.

use std::sync::Arc;

use flare_im_core_engine_bindings_runtime::request::InvokeRequestJson;
use flare_im_core_engine_bindings_runtime::{
    binding_response_to_value, boundary_error_js, is_extension_lifecycle_operation, sdk_error_js,
};
use flare_im_transport::client::wasm_tokio::run_async;
use js_sys::Function;
use serde::Serialize;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};

use super::events::set_event_callback;
use super::picture_transcoder::{WasmPictureTranscoder, set_picture_drawer};
use super::session::{WasmSdkState, WasmSessionHost};
use super::token_refresh::{WasmTokenRefresher, set_refresh_callback};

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

impl Drop for FlareImWasmRuntime {
    fn drop(&mut self) {
        self.state.close();
    }
}

/// The Rust side of the handle, for a downstream wasm crate that wraps it: the pack installs
/// its extension on the client and registers its dispatcher on that client's slots via
/// [`flare_im_core_engine_bindings_runtime::register_extension_dispatcher`]. `invoke` routes
/// the pack's namespace using those slots.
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

    pub fn session_host(&self) -> WasmSessionHost {
        self.state.host.clone()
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
        if !self.state.host.storage.is_closed() {
            set_event_callback(self.state.host.runtime_id, callback);
        }
    }

    /// 页面托管令牌时装上续期函数：连接被网关按鉴权拒绝后核心调用 `callback()`，它返回新的连接令牌
    /// （字符串或 Promise），换不到返回 `null`；传 `undefined` 卸下。SDK 托管令牌（初始化配置里有
    /// `auth`，空对象也算）时不需要。
    #[wasm_bindgen(js_name = setConnectTokenRefresher)]
    pub fn set_connect_token_refresher(&self, callback: Option<Function>) -> js_sys::Promise {
        if self.state.host.storage.is_closed() {
            return js_sys::Promise::reject(&js_error(
                "wasm.disposed",
                "setConnectTokenRefresher",
                "runtime disposed",
            ));
        }
        let runtime_id = self.state.host.runtime_id;
        let refresher = set_refresh_callback(runtime_id, callback).then(|| {
            Arc::new(WasmTokenRefresher::new(runtime_id))
                as Arc<dyn flare_im_core_engine::spi::ConnectTokenRefresher>
        });
        let client = self.state.client();
        future_to_promise(async move {
            run_async(async move {
                client.set_connect_token_refresher(refresher).await;
                Ok(JsValue::UNDEFINED)
            })
            .await
        })
    }

    /// 页面的图片编解码，`sdk.login` 前装：发图时核心按策略请它解码、缩放、编码 JPEG（入参与返回见
    /// `picture_transcoder`），缩略图、压缩、blurhash 由核心决定和计算。不装时图片原样发出；传
    /// `undefined` 卸下。
    #[wasm_bindgen(js_name = setPictureTranscoder)]
    pub fn set_picture_transcoder(&self, drawer: Option<Function>) -> js_sys::Promise {
        if self.state.host.storage.is_closed() {
            return js_sys::Promise::reject(&js_error(
                "wasm.disposed",
                "setPictureTranscoder",
                "runtime disposed",
            ));
        }
        let runtime_id = self.state.host.runtime_id;
        let transcoder = set_picture_drawer(runtime_id, drawer).then(|| {
            Arc::new(WasmPictureTranscoder::new(runtime_id))
                as Arc<dyn flare_im_core_engine::prelude::MediaTranscoder>
        });
        let client = self.state.client();
        future_to_promise(async move {
            run_async(async move {
                client.set_media_transcoder(transcoder).await;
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
        self.state
            .host
            .storage
            .set_host(&host)
            .map_err(|error| sdk_error_js(&error, Some("setStorageHost")))
    }

    #[wasm_bindgen(js_name = clearStorageHost)]
    pub fn clear_storage_host(&self) {
        self.state.host.storage.clear_host();
    }

    #[wasm_bindgen(js_name = storageHostConfigured)]
    pub fn storage_host_configured(&self) -> bool {
        self.state.host.storage.host_configured()
    }

    /// The cancellation promise belongs to this submission only. Resolving it
    /// abandons a cancellable local waiter, without undoing a remote write.
    #[wasm_bindgen]
    pub fn invoke(
        &self,
        operation: &str,
        request_json: String,
        cancellation: Option<js_sys::Promise>,
    ) -> js_sys::Promise {
        let operation = operation.to_string();
        let request_json = InvokeRequestJson::new(&operation, request_json);
        let state = self.state.clone();
        let client = state.client();
        let slots = client.extension_slots();
        let mut invocation = state.invocations.begin(&slots, &operation);
        let cancellable = invocation.is_cancellable();
        // Only transitions that change the account or its active link exclude
        // other transitions. Reads and host-dependent tasks take no such lock.
        let lifecycle = matches!(
            operation.as_str(),
            "sdk.init"
                | "sdk.prepare"
                | "sdk.login"
                | "sdk.connect"
                | "sdk.logout"
                | "sdk.uninit"
                | "connection.disconnect"
                | "connection.reconnect_now"
        ) || is_extension_lifecycle_operation(&slots, &operation);
        let generation = client.session_generation_snapshot();
        let submitted = flare_im_core_engine_bindings_runtime::invoke::submit_extension(
            state.as_ref(),
            &operation,
        );
        let scoped =
            flare_im_core_engine_bindings_runtime::is_session_scoped_operation(&slots, &operation)
                || matches!(
                    operation.as_str(),
                    "sdk.connect" | "sdk.logout" | "sdk.uninit"
                );
        future_to_promise(run_async(async move {
            let _transition = if lifecycle && !state.host.storage.is_closed() {
                Some(state.lifecycle.lock().await)
            } else {
                None
            };
            if state.host.storage.is_closed() {
                return Err(js_error("wasm.disposed", &operation, "runtime disposed"));
            }
            if scoped && state.client().session_generation_snapshot() != generation {
                let error = flare_im_core_engine::CoreSdkError::localized(
                    flare_im_core_engine::ErrorCode::NotConnected,
                    "Session changed before operation started",
                );
                return Err(map_sdk_err(&operation, error));
            }
            let browser_cancelled = async move {
                if let Some(signal) = cancellation {
                    let _ = JsFuture::from(signal).await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            tokio::select! {
                biased;
                _ = async { tokio::select! {
                    _ = invocation.cancelled() => {},
                    _ = browser_cancelled => {},
                } }, if cancellable => Err(js_error(
                    "wasm.operation_cancelled", &operation,
                    "Local operation cancelled; remote writes may already have committed",
                )),
                // Keep the dispatch future off the browser's Wasm stack when scheduling it.
                result = Box::pin(invoke_impl(&state, &operation, request_json.as_str(), submitted)) => result,
            }
        }))
    }

    #[wasm_bindgen(js_name = cancelPendingInvocations)]
    pub fn cancel_pending_invocations(&self) -> bool {
        self.state.invocations.cancel_pending()
    }

    pub fn dispose(&self) -> js_sys::Promise {
        self.state.close();
        let state = self.state.clone();
        future_to_promise(async move {
            run_async(async move {
                let _transition = state.lifecycle.lock().await;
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
    state: &WasmSdkState,
    operation: &str,
    request_json: &str,
    submitted: flare_im_core_engine::Result<
        Option<flare_im_core_engine_bindings_runtime::invoke::SubmittedExtension>,
    >,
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
            let user_id = request_user_id(&request, operation)?;
            let token = request_token(&request);
            let client = state.client();
            let host = state.host.clone();
            client
                .login(user_id, token, host.account_db(), move |bus, _| {
                    host.attach_events(bus.subscribe_shared_raw())
                })
                .await
                .map_err(|err| map_sdk_err(operation, err))?;
            Ok(Value::Null)
        }
        "sdk.prepare" => {
            let request = parse_request(request_json)?;
            let user_id = request_user_id(&request, operation)?;
            let client = state.client();
            let rx = client
                .prepare_with_event_receiver(user_id, state.host.account_db())
                .await
                .map_err(|e| map_sdk_err(operation, e))?;
            state.host.attach_events(rx);
            Ok(Value::Null)
        }
        "sdk.connect" => {
            let request = parse_request(request_json)?;
            let user_id = request_user_id(&request, operation)?;
            let token = request_token(&request);
            let client = state.client();
            client
                .connect(user_id, token)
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
            state.close();
            state
                .logout()
                .await
                .map_err(|e| map_sdk_err(operation, e))?;
            Ok(Value::Null)
        }
        "event.subscribe" => Ok(json!({ "id": 1 })),
        "event.unsubscribe" | "event.unsubscribe_all" => Ok(Value::Null),
        operation => flare_im_core_engine_bindings_runtime::invoke::invoke_submitted_json(
            state,
            operation,
            request_json,
            submitted.map_err(|error| map_sdk_err(operation, error))?,
        )
        .await
        .map(binding_response_to_value)
        .map_err(|e| map_sdk_err(operation, e)),
    }?;

    result
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| js_error("wasm.serialize_failed", operation, error))
}

fn request_user_id<'a>(request: &'a Value, operation: &str) -> Result<&'a str, JsValue> {
    request
        .get("userId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| js_error("invalidParameter", operation, "userId is required"))
}

fn request_token(request: &Value) -> Option<&str> {
    request
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.trim().is_empty())
}
