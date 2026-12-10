use super::*;

impl Contracts {
    pub(super) fn write_dispatch_outputs(&self, root: &Path, check: bool) -> Result<()> {
        write_generated_outputs(self.dispatch_outputs(root)?, check, "cargo xtask codegen")
    }

    pub(super) fn dispatch_outputs(&self, root: &Path) -> Result<Vec<GeneratedOutput>> {
        let out_dir = root.join("bindings/shared/src/generated/dispatch");
        let mut outputs = vec![GeneratedOutput {
            path: out_dir.join("mod.rs"),
            content: rustfmt_generated_rust(&self.render_dispatch_mod())?,
        }];
        for group in &self.dispatch.groups {
            outputs.push(GeneratedOutput {
                path: out_dir.join(format!("{}.rs", group.id)),
                content: rustfmt_generated_rust(&render_dispatch_group(group)?)?,
            });
        }
        Ok(outputs)
    }

    pub(super) fn render_dispatch_mod(&self) -> String {
        let mut lines = vec![dispatch_header().to_string()];
        for group in &self.dispatch.groups {
            lines.push(format!("pub mod {};", group.id));
        }
        lines.push(String::new());
        for group in &self.dispatch.groups {
            lines.push(format!("pub use {}::{};", group.id, group.dispatch_fn));
            lines.push(format!("pub use {}::{};", group.id, group.is_fn));
            lines.push(format!("pub use {}::{};", group.id, group.ops_const));
        }
        lines.push(String::new());
        lines.join("\n")
    }

    pub(super) fn write_platform_outputs(&self, root: &Path, check: bool) -> Result<()> {
        write_generated_outputs(self.platform_outputs(root)?, check, "cargo xtask codegen")
    }

    pub(super) fn platform_outputs(&self, root: &Path) -> Result<Vec<GeneratedOutput>> {
        Ok(vec![
            GeneratedOutput {
                path: root.join("bindings/c/src/generated/json_dispatch.rs"),
                content: rustfmt_generated_rust(&self.render_c_json_dispatch())?,
            },
            GeneratedOutput {
                path: root.join("bindings/c/src/generated/invoke.rs"),
                content: rustfmt_generated_rust(&render_c_invoke())?,
            },
            GeneratedOutput {
                path: root.join("bindings/tauri/src/generated/handler.rs"),
                content: rustfmt_generated_rust(&self.render_tauri_handler())?,
            },
            GeneratedOutput {
                path: root.join("bindings/tauri/src/generated/invoke.rs"),
                content: rustfmt_generated_rust(&render_tauri_invoke())?,
            },
            GeneratedOutput {
                path: root.join("bindings/wasm/src/generated/bindings.rs"),
                content: rustfmt_generated_rust(&render_wasm_bindings())?,
            },
            GeneratedOutput {
                path: root.join("bindings/uniffi/src/generated/invoke.rs"),
                content: rustfmt_generated_rust(&render_uniffi_invoke())?,
            },
        ])
    }

    pub(super) fn c_dispatch_channels(&self) -> Vec<CDispatchChannel> {
        let mut seen = BTreeSet::new();
        let mut channels = Vec::new();
        for method in self.apis.modules.iter().flat_map(|module| &module.methods) {
            for (symbol, dispatch_op) in c_api_entries(method.c.as_ref()) {
                if dispatch_op.is_none() || !seen.insert(symbol.clone()) {
                    continue;
                }
                let channel = c_symbol_channel(&symbol);
                let runtime_group = if channel == "message_build" {
                    "message_build".to_string()
                } else {
                    channel.replace("_dispatch", "")
                };
                channels.push(CDispatchChannel {
                    symbol,
                    channel,
                    runtime_group,
                });
            }
        }
        channels.sort_by_key(|channel| c_dispatch_channel_order(&channel.channel));
        channels
    }

    pub(super) fn tauri_lifecycle_commands(&self) -> Vec<String> {
        // 需要 AppHandle 或宿主状态的专用命令；令牌续期要向前端发事件并保存配对表。
        let keep = [
            "sdk_init",
            "sdk_login",
            "sdk_prepare",
            "sdk_connect",
            "sdk_logout",
            "sdk_set_connect_token_refresher",
            "sdk_complete_connect_token_refresh",
        ];
        let mut found = Vec::new();
        for method in self.apis.modules.iter().flat_map(|module| &module.methods) {
            if let Some(tauri) = method.tauri.as_deref()
                && keep.contains(&tauri)
            {
                found.push(tauri.to_string());
            }
        }
        keep.iter()
            .filter(|command| found.iter().any(|value| value == *command))
            .map(|command| (*command).to_string())
            .collect()
    }

    pub(super) fn render_c_json_dispatch(&self) -> String {
        let blocks = self
            .c_dispatch_channels()
            .iter()
            .map(render_c_json_dispatch_block)
            .collect::<String>();
        format!(
            "{header}#![allow(clippy::too_many_lines)]\n\n\
             use std::ffi::{{c_char, c_void}};\n\n\
             use crate::dispatch_common::{{json_dispatch_entry, message_build_dispatch_entry}};\n\
             use crate::types::{{FlareHandle, FlareResultCallback}};\n\n\
             {blocks}\n",
            header = platform_header()
        )
    }

    pub(super) fn render_tauri_handler(&self) -> String {
        let lifecycle_paths = self
            .tauri_lifecycle_commands()
            .iter()
            .map(|command| format!("crate::commands::lifecycle::{command}"))
            .collect::<Vec<_>>()
            .join(",\n        ");
        format!(
            "{header}#![allow(dead_code)]\n\n\
             pub fn im_invoke_handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + 'static {{\n\
             \x20   tauri::generate_handler![\n\
             \x20       crate::generated::invoke::sdk_invoke_json,\n\
             \x20       crate::commands::lifecycle::sdk_ffi_contract_version,\n\
             \x20       {lifecycle_paths}\n\
             \x20   ]\n\
             }}\n",
            header = platform_header()
        )
    }

    pub(super) fn write_direct_invoke_outputs(&self, root: &Path, check: bool) -> Result<()> {
        write_generated_outputs(
            self.direct_invoke_outputs(root)?,
            check,
            "cargo xtask codegen",
        )
    }

    pub(super) fn write_c_typed_abi_outputs(&self, root: &Path, check: bool) -> Result<()> {
        write_generated_outputs(
            self.c_typed_abi_outputs(root)?,
            check,
            "cargo xtask codegen",
        )
    }

    pub(super) fn c_typed_abi_outputs(&self, root: &Path) -> Result<Vec<GeneratedOutput>> {
        Ok(vec![GeneratedOutput {
            path: root.join("bindings/c/src/generated/typed_abi.rs"),
            content: rustfmt_generated_rust(&self.render_c_typed_abi()?)?,
        }])
    }

    pub(super) fn render_c_typed_abi(&self) -> Result<String> {
        let exports = self
            .c_typed_abi
            .exports
            .iter()
            .map(render_c_typed_abi_export)
            .collect::<Result<Vec<_>>>()?
            .join("");
        Ok(format!(
            "{header}\n\
             use std::ffi::{{c_char, c_void}};\n\n\
             use crate::abi;\n\
             use crate::dispatch_common::{{typed_invoke_json, typed_invoke_send_ack, typed_invoke_unit}};\n\
             use crate::executor::{{return_error, CallbackContext}};\n\
             use crate::helpers::{{c_str_to_string, parse_json, parse_upload_options}};\n\
             use crate::registry::require_instance;\n\
             use crate::types::{{FlareBytesView, FlareHandle, FlareResultCallback}};\n\
             {exports}",
            header = c_typed_abi_header()
        ))
    }

    pub(super) fn direct_invoke_outputs(&self, root: &Path) -> Result<Vec<GeneratedOutput>> {
        Ok(vec![GeneratedOutput {
            path: root.join("bindings/shared/src/generated/direct_invoke.rs"),
            content: rustfmt_generated_rust(&self.render_direct_invoke()?)?,
        }])
    }

    pub(super) fn render_direct_invoke(&self) -> Result<String> {
        let route_items = self
            .direct_invoke
            .routes
            .iter()
            .map(render_direct_invoke_route_item)
            .collect::<Vec<_>>()
            .join(",\n    ");
        let route_bool_arms = self
            .direct_invoke
            .routes
            .iter()
            .map(render_direct_invoke_route_bool_arm)
            .collect::<Vec<_>>()
            .join("\n");
        let arms = self
            .direct_invoke
            .routes
            .iter()
            .map(render_direct_invoke_match_arm)
            .collect::<Result<Vec<_>>>()?
            .join("\n");

        Ok(format!(
            "{header}\n\
             use flare_im_core_engine::serde_json::{{self, Value}};\n\n\
             use crate::dispatch_support;\n\
             use crate::{{BindingResponse, InvokeSession}};\n\
             use flare_im_core_engine::Result;\n\
             use flare_im_core_engine::SdkState;\n\n\
             /// Routes handled outside JSON dispatch match tables.\n\
             pub const DIRECT_INVOKE_ROUTES: &[&str] = &[\n\
             \x20   {route_items},\n\
             ];\n\n\
             pub fn is_direct_invoke_route(route: &str) -> bool {{\n\
             \x20   match route {{\n\
             {route_bool_arms}\n\
             \x20       _ => false,\n\
             \x20   }}\n\
             }}\n\n\
             fn sdk_state_json(state: SdkState) -> (&'static str, i32) {{\n\
             \x20   use SdkState as S;\n\
             \x20   match state {{\n\
             \x20       S::Disconnected => (\"disconnected\", 0),\n\
             \x20       S::Connecting => (\"connecting\", 1),\n\
             \x20       S::Connected => (\"connected\", 2),\n\
             \x20       S::Ready => (\"ready\", 3),\n\
             \x20       S::Reconnecting => (\"reconnecting\", 4),\n\
             \x20   }}\n\
             }}\n\n\
             #[derive(flare_im_core_engine::serde::Deserialize)]\n\
             #[serde(crate = \"flare_im_core_engine::serde\", rename_all = \"camelCase\")]\n\
             struct SyncMessagesDirectRequest {{\n\
             \x20   conversation_id: String,\n\
             \x20   last_seq: u64,\n\
             \x20   #[serde(default)]\n\
             \x20   limit: Option<i32>,\n\
             }}\n\n\
             pub async fn dispatch_direct(\n\
             \x20   session: &impl InvokeSession,\n\
             \x20   route: &str,\n\
             \x20   request: &mut Value,\n\
             ) -> Result<BindingResponse> {{\n\
             \x20   match route {{\n\
             {arms}\n\
             \x20       _ => Err(crate::binding_operation_not_supported(route)),\n\
             \x20   }}\n\
             }}\n\n\
             pub async fn dispatch_direct_json(\n\
             \x20   session: &impl InvokeSession,\n\
             \x20   route: &str,\n\
             \x20   request_json: &str,\n\
             ) -> Result<BindingResponse> {{\n\
             \x20   match route {{\n\
             \x20       \"sync.messages\" => {{\n\
             \x20           let client = session.client();\n\
             \x20           let request = dispatch_support::from_json_str::<SyncMessagesDirectRequest>(request_json, \"sync messages request\")?;\n\
             \x20           client.sync_messages(&request.conversation_id, request.last_seq, request.limit.unwrap_or(50)).await?;\n\
             \x20           Ok(BindingResponse::unit())\n\
             \x20       }}\n\
             \x20       \"sync.conversation_summaries_with_versions\" => {{\n\
             \x20           let client = session.client();\n\
             \x20           let request = dispatch_support::from_json_str::<flare_im_core_engine::model::SyncConversationSummariesRequest>(request_json, \"sync conversation summaries request\")?;\n\
             \x20           let response = client.sync_conversation_summaries_with_versions(request).await?;\n\
             \x20           dispatch_support::json(response)\n\
             \x20       }}\n\
             \x20       _ => {{\n\
             \x20           let mut request = dispatch_support::dispatch_params_from_json(request_json)?;\n\
             \x20           dispatch_direct(session, route, &mut request).await\n\
             \x20       }},\n\
             \x20   }}\n\
             }}\n",
            header = direct_invoke_header()
        ))
    }

    pub(super) fn write_event_outputs(&self, root: &Path, check: bool) -> Result<()> {
        write_generated_outputs(self.event_outputs(root)?, check, "cargo xtask codegen")
    }

    pub(super) fn event_outputs(&self, root: &Path) -> Result<Vec<GeneratedOutput>> {
        Ok(vec![
            GeneratedOutput {
                path: root.join("bindings/shared/src/generated/event_codes.rs"),
                content: rustfmt_generated_rust(&self.render_event_codes())?,
            },
            GeneratedOutput {
                path: root.join("bindings/shared/src/generated/event_registry.rs"),
                content: rustfmt_generated_rust(&self.render_runtime_event_registry())?,
            },
            GeneratedOutput {
                path: root.join("bindings/tauri/src/generated/event_emit.rs"),
                content: rustfmt_generated_rust(&render_tauri_event_emit())?,
            },
            GeneratedOutput {
                path: root.join("bindings/wasm/src/generated/events.rs"),
                content: rustfmt_generated_rust(&self.render_wasm_events())?,
            },
            GeneratedOutput {
                path: root.join("bindings/uniffi/src/generated/events.rs"),
                content: rustfmt_generated_rust(&self.render_uniffi_events())?,
            },
        ])
    }

    pub(super) fn render_event_codes(&self) -> String {
        let mut lines = vec![
            generated_events_header(),
            "pub const FLARE_EVENT_UNKNOWN: i32 = 0;".to_string(),
        ];
        for event in &self.events.events {
            lines.push(format!(
                "pub const {}: i32 = {};",
                event.c_code_name, event.c_code
            ));
        }
        lines.push(String::new());
        lines.join("\n")
    }

    pub(super) fn render_runtime_event_registry(&self) -> String {
        let mut lines = vec![
            generated_events_header(),
            "/// Stable C event code -> contract id -> Tauri event name (`im://*`, `connection://*`, `access://*`).".to_string(),
            "pub const EVENT_ROUTE_TABLE: &[(i32, &str, &str)] = &[".to_string(),
        ];
        for event in self
            .events
            .events
            .iter()
            .filter(|event| event.is_tauri_route())
        {
            lines.push(format!(
                "    ({}, {}, {}),",
                event.c_code,
                rust_string_literal(&event.id),
                rust_string_literal(event.tauri.as_deref().unwrap_or_default())
            ));
        }
        lines.extend(
            [
                "];",
                "",
                "pub fn contract_event_id_for_code(code: i32) -> Option<&'static str> {",
                "    EVENT_ROUTE_TABLE",
                "        .iter()",
                "        .find(|(c, _, _)| *c == code)",
                "        .map(|(_, id, _)| *id)",
                "}",
                "",
                "pub fn tauri_event_name_for_code(code: i32) -> Option<&'static str> {",
                "    EVENT_ROUTE_TABLE",
                "        .iter()",
                "        .find(|(c, _, _)| *c == code)",
                "        .map(|(_, _, name)| *name)",
                "}",
                "",
            ]
            .into_iter()
            .map(str::to_string),
        );
        lines.join("\n")
    }

    pub(super) fn render_wasm_events(&self) -> String {
        let mut lines = vec![
            generated_events_header(),
            "/// Canonical contract event ids (parity with L3 SDK).".to_string(),
            "pub const CONTRACT_EVENT_IDS: &[&str] = &[".to_string(),
        ];
        for event in &self.events.events {
            lines.push(format!("    {},", rust_string_literal(&event.id)));
        }
        lines.extend(
            [
                "];",
                "",
                "/// `(contract_event_id, web_event_name)` when a web adapter maps `im://*` names.",
                "pub const WEB_EVENT_ROUTES: &[(&str, &str)] = &[",
            ]
            .into_iter()
            .map(str::to_string),
        );
        for event in self
            .events
            .events
            .iter()
            .filter(|event| event.is_tauri_route())
        {
            lines.push(format!(
                "    ({}, {}),",
                rust_string_literal(&event.id),
                rust_string_literal(event.tauri.as_deref().unwrap_or_default())
            ));
        }
        lines.extend(["];", ""].into_iter().map(str::to_string));
        lines.join("\n")
    }

    pub(super) fn render_uniffi_events(&self) -> String {
        let mut lines = vec![
            generated_events_header(),
            "/// Contract event id <-> stable C ABI code.".to_string(),
            "pub const EVENT_CODE_TABLE: &[(&str, i32)] = &[".to_string(),
        ];
        for event in &self.events.events {
            lines.push(format!(
                "    ({}, {}),",
                rust_string_literal(&event.id),
                event.c_code
            ));
        }
        lines.extend(["];", ""].into_iter().map(str::to_string));
        lines.join("\n")
    }
}
