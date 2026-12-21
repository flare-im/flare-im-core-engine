//! The shared Tauri JSON command captures the operation before spawning its IPC future.

use flare_im_core_engine::serde_json::Value;
use flare_im_core_engine_bindings_runtime::{
    binding_response_to_value,
    invoke::{invoke_submitted_json, submit_extension},
    request::InvokeRequestJson,
    sdk_error_value,
};
use tauri::{
    Runtime, State,
    ipc::{CommandArg, CommandItem, Invoke, InvokeError},
};

use crate::SdkState;

/// Submit an SDK operation on the current binding context. Errors use the structured SDK value.
pub fn sdk_invoke_json(
    state: State<'_, SdkState>,
    api_id: String,
    request_json: String,
) -> impl std::future::Future<Output = Result<Value, Value>> + use<> {
    let submitted = submit_extension(&*state, &api_id);
    let client = state.client();
    async move {
        let request = InvokeRequestJson::new(&api_id, request_json);
        let error = |error| sdk_error_value(&error, Some(&api_id));
        invoke_submitted_json(
            &client,
            &api_id,
            request.as_str(),
            submitted.map_err(error)?,
        )
        .await
        .map(binding_response_to_value)
        .map_err(error)
    }
}

// Tauri's async command wrapper would first decode and call the function on the executor.
// Keep the generate_handler registration and decode with Tauri's CommandArg at submission.
#[doc(hidden)]
#[macro_export]
macro_rules! __tauri_command_name_sdk_invoke_json {
    () => {
        "sdk_invoke_json"
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __cmd__sdk_invoke_json {
    (@metadata) => {
        tauri::ipc::CommandMetadata::__new(
            "sdk_invoke_json",
            "Submit an SDK operation on the current binding context.",
            None,
            &["state", "apiId", "requestJson"],
        )
    };
    ($path:path, $invoke:ident) => {
        $crate::commands::invoke::dispatch($invoke)
    };
}

#[doc(hidden)]
pub use crate::{__cmd__sdk_invoke_json, __tauri_command_name_sdk_invoke_json};

fn command_arg<'a, R: Runtime, T: CommandArg<'a, R>>(
    invoke: &'a Invoke<R>,
    key: &'static str,
) -> Result<T, InvokeError> {
    T::from_command(CommandItem {
        plugin: None,
        name: "sdk_invoke_json",
        key,
        message: &invoke.message,
        acl: &invoke.acl,
    })
}

#[doc(hidden)]
pub fn dispatch<R: Runtime>(invoke: Invoke<R>) -> bool {
    let result = (|| {
        let state = command_arg(&invoke, "state")?;
        let api_id = command_arg(&invoke, "apiId")?;
        let request_json = command_arg(&invoke, "requestJson")?;
        Ok(sdk_invoke_json(state, api_id, request_json))
    })();
    match result {
        Ok(future) => invoke
            .resolver
            .respond_async(async move { future.await.map_err(InvokeError::from) }),
        Err(error) => invoke.resolver.invoke_error(error),
    }
    true
}
