//! Tauri commands for session lifecycle and contract invocation.

pub mod invoke;
pub mod lifecycle;

pub use invoke::sdk_invoke_json;
#[doc(hidden)]
pub use invoke::{__cmd__sdk_invoke_json, __tauri_command_name_sdk_invoke_json};
pub use lifecycle::*;

/// What every command rejects with: the structured error (`sdk_error_value`), so the
/// frontend reads `code`, `reason` and the typed facts instead of parsing a message.
pub type CommandError = flare_im_core_engine::serde_json::Value;

#[inline]
pub(crate) fn map_sdk_err(e: flare_im_core_engine::CoreSdkError) -> CommandError {
    flare_im_core_engine_bindings_runtime::sdk_error_value(&e, None)
}
