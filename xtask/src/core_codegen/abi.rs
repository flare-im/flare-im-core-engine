use super::*;

pub(super) fn render_cstr_arg(param: &str, label: &str) -> String {
    let msg = rust_string_literal(label);
    format!(
        "let {param} = match c_str_to_string({param}) {{\n\
         \x20   Ok(s) => s,\n\
         \x20   Err(code) => {{\n\
         \x20       let ctx = CallbackContext::new(context, callback);\n\
         \x20       return_error(&ctx, code, {msg});\n\
         \x20       return code;\n\
         \x20   }}\n\
         }};"
    )
}

pub(super) fn render_upload_options_prelude(name: &str) -> String {
    format!(
        "let upload_options = match parse_upload_options({name}) {{\n\
         \x20   Ok(v) => v,\n\
         \x20   Err(code) => {{\n\
         \x20       let ctx = CallbackContext::new(context, callback);\n\
         \x20       return_error(&ctx, code, \"Invalid upload options\");\n\
         \x20       return code;\n\
         \x20   }}\n\
         }};\n\
         let upload_options_value = match upload_options {{\n\
         \x20   Some(opts) => serde_json::json!({{\n\
         \x20       \"chunkSize\": opts.chunk_size,\n\
         \x20       \"purpose\": opts.purpose.as_str(),\n\
         \x20       \"transferId\": opts.transfer_id,\n\
         \x20   }}),\n\
         \x20   None => serde_json::Value::Null,\n\
         }};"
    )
}

pub(super) fn render_c_typed_arg_parse(
    arg: &CTypedAbiArg,
    with_callback: bool,
) -> Result<(String, Vec<String>)> {
    let name = arg.name.as_str();
    let ctx_setup = if with_callback {
        "let ctx = CallbackContext::new(context, callback);"
    } else {
        ""
    };
    match arg.arg_type.as_str() {
        "c_str" => {
            if with_callback {
                Ok((
                    format!("{name}: *const c_char"),
                    vec![render_cstr_arg(name, &format!("Invalid {name}"))],
                ))
            } else {
                Ok((
                    format!("{name}: *const c_char"),
                    vec![format!(
                        "let {name} = match c_str_to_string({name}) {{\n\
                         \x20   Ok(s) => s,\n\
                         \x20   Err(_) => return false,\n\
                         }};"
                    )],
                ))
            }
        }
        "u64" => Ok((format!("{name}: u64"), Vec::new())),
        "i32" => Ok((format!("{name}: i32"), Vec::new())),
        "bool" => Ok((format!("{name}: bool"), Vec::new())),
        "upload_options" => Ok((
            format!("{name}: *const c_char"),
            vec![render_upload_options_prelude(name)],
        )),
        "bytes_view" => Ok((
            format!("{name}: FlareBytesView"),
            vec![format!(
                "if {name}.ptr.is_null() || {name}.len == 0 {{\n\
                 \x20   {ctx_setup}\n\
                 \x20   return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid bytes\");\n\
                 \x20   return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
                 }}\n\
                 let payload = unsafe {{ std::slice::from_raw_parts({name}.ptr, {name}.len) }}.to_vec();"
            )],
        )),
        "request_json" => Ok((
            format!("{name}: *const c_char"),
            vec![format!(
                "let params_json = match c_str_to_string({name}) {{\n\
                 \x20   Ok(s) => s,\n\
                 \x20   Err(code) => {{\n\
                 \x20       {ctx_setup}\n\
                 \x20       return_error(&ctx, code, \"Invalid request JSON\");\n\
                 \x20       return code;\n\
                 \x20   }}\n\
                 }};\n\
                 if serde_json::from_str::<Box<serde_json::value::RawValue>>(&params_json).is_err() {{\n\
                 \x20   {ctx_setup}\n\
                 \x20   return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid request JSON\");\n\
                 \x20   return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
                 }};"
            )],
        )),
        "json_vec" => Ok((
            format!("{name}: *const c_char"),
            vec![
                render_cstr_arg(name, &format!("Invalid {name}")),
                format!(
                    "let {name} = match serde_json::from_str::<Vec<String>>(&{name}) {{\n\
                     \x20   Ok(v) => v,\n\
                     \x20   Err(_) => {{\n\
                     \x20       {ctx_setup}\n\
                     \x20       return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid user_ids_json\");\n\
                     \x20       return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
                     \x20   }}\n\
                     }};"
                ),
            ],
        )),
        "json_message" => Ok((
            format!("{name}: *const c_char"),
            vec![format!(
                "let message: flare_im_core_engine::model::IMMessage = match parse_json({name}) {{\n\
                 \x20   Ok(m) => m,\n\
                 \x20   Err(code) => {{\n\
                 \x20       {ctx_setup}\n\
                 \x20       return_error(&ctx, code, \"Invalid message JSON\");\n\
                 \x20       return code;\n\
                 \x20   }}\n\
                 }};"
            )],
        )),
        other => bail!("unsupported c_typed_abi arg type: {other}"),
    }
}

pub(super) fn render_c_typed_params_build(
    args: &[CTypedAbiArg],
    with_callback: bool,
) -> Vec<String> {
    if args.is_empty() {
        return vec!["let params_json = \"null\".to_string();".to_string()];
    }
    if args.len() == 1 && args[0].arg_type == "request_json" {
        return Vec::new();
    }
    if args.len() == 1 && args[0].arg_type == "json_message" {
        return vec![
            "let params_json = match serde_json::to_string(&message) {\n\
             \x20   Ok(s) => s,\n\
             \x20   Err(_) => {\n\
             \x20       let ctx = CallbackContext::new(context, callback);\n\
             \x20       return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid message\");\n\
             \x20       return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
             \x20   }\n\
             };"
                .to_string(),
        ];
    }

    let mut prelude = Vec::new();
    let mut fields = Vec::new();
    for arg in args {
        let key = arg.json_key.clone().unwrap_or_else(|| wire_key(&arg.name));
        match arg.arg_type.as_str() {
            "request_json" => {}
            "json_message" => {
                prelude.push(
                    "let message_value = match serde_json::to_value(&message) {\n\
                     \x20   Ok(v) => v,\n\
                     \x20   Err(_) => {\n\
                     \x20       let ctx = CallbackContext::new(context, callback);\n\
                     \x20       return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid message\");\n\
                     \x20       return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
                     \x20   }\n\
                     };"
                        .to_string(),
                );
                fields.push(format!("{}: message_value", rust_string_literal(&key)));
            }
            "json_vec" => {
                prelude.push(format!(
                    "let {name}_value = match serde_json::to_value(&{name}) {{\n\
                     \x20   Ok(v) => v,\n\
                     \x20   Err(_) => {{\n\
                     \x20       let ctx = CallbackContext::new(context, callback);\n\
                     \x20       return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid user_ids\");\n\
                     \x20       return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
                     \x20   }}\n\
                     }};",
                    name = arg.name
                ));
                fields.push(format!("{}: {}_value", rust_string_literal(&key), arg.name));
            }
            "upload_options" => {
                fields.push(format!(
                    "{}: upload_options_value",
                    rust_string_literal(&key)
                ));
            }
            "bytes_view" => {
                prelude.push(
                    "let bytes_value = match serde_json::to_value(&payload) {\n\
                     \x20   Ok(v) => v,\n\
                     \x20   Err(_) => {\n\
                     \x20       let ctx = CallbackContext::new(context, callback);\n\
                     \x20       return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid bytes\");\n\
                     \x20       return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
                     \x20   }\n\
                     };"
                        .to_string(),
                );
                fields.push(format!("{}: bytes_value", rust_string_literal(&key)));
            }
            _ => fields.push(format!("{}: {}", rust_string_literal(&key), arg.name)),
        }
    }
    prelude.push(format!(
        "let params = serde_json::json!({{{}}});",
        fields.join(", ")
    ));
    if with_callback {
        prelude.push(
            "let params_json = match serde_json::to_string(&params) {\n\
             \x20   Ok(s) => s,\n\
             \x20   Err(_) => {\n\
             \x20       let ctx = CallbackContext::new(context, callback);\n\
             \x20       return_error(&ctx, crate::error_convert::FLARE_ERR_INVALID_PARAM, \"Invalid typed ABI params\");\n\
             \x20       return crate::error_convert::FLARE_ERR_INVALID_PARAM;\n\
             \x20   }\n\
             };"
                .to_string(),
        );
    } else {
        prelude.push(
            "let params_json = match serde_json::to_string(&params) {\n\
             \x20   Ok(s) => s,\n\
             \x20   Err(_) => return false,\n\
             };"
            .to_string(),
        );
    }
    prelude
}

pub(super) fn render_c_typed_abi_export(entry: &CTypedAbiExport) -> Result<String> {
    match entry.kind.as_str() {
        "invoke_unit" | "invoke_json" | "invoke_send_ack" => render_c_typed_async_invoke(entry),
        other => bail!("unsupported c_typed_abi export kind: {other}"),
    }
}

pub(super) fn render_c_typed_async_invoke(entry: &CTypedAbiExport) -> Result<String> {
    let api_id = entry
        .api_id
        .as_deref()
        .with_context(|| format!("c_typed_abi export {} requires api_id", entry.symbol))?;
    let invoke_fn = match entry.kind.as_str() {
        "invoke_unit" => "typed_invoke_unit",
        "invoke_json" => "typed_invoke_json",
        "invoke_send_ack" => "typed_invoke_send_ack",
        other => bail!("unsupported c_typed_abi invoke kind: {other}"),
    };
    let mut arg_decls = Vec::new();
    let mut body_lines = Vec::new();
    for arg in &entry.args {
        let (decl, lines) = render_c_typed_arg_parse(arg, true)?;
        arg_decls.push(decl);
        body_lines.extend(lines);
    }
    body_lines.extend(render_c_typed_params_build(&entry.args, true));
    let body = indent_lines(&body_lines, "        ");
    let arg_section = render_c_arg_section(&arg_decls);
    Ok(format!(
        "\n#[unsafe(no_mangle)]\n\
         pub extern \"C\" fn {symbol}(\n\
         \x20   handle: FlareHandle,\n\
         {arg_section}    context: *mut c_void,\n\
         \x20   callback: FlareResultCallback,\n\
         ) -> i32 {{\n\
         \x20   abi::catch_ffi_i32(|| {{\n\
         \x20       let instance = match require_instance(handle) {{\n\
         \x20           Ok(i) => i,\n\
         \x20           Err(e) => return e,\n\
         \x20       }};\n\
         {body}\n\
         \x20       let ctx = CallbackContext::new(context, callback);\n\
         \x20       let api_id = {api_id};\n\
         \x20       {invoke_fn}(instance, ctx, api_id, params_json);\n\
         \x20       0\n\
         \x20   }})\n\
         }}\n",
        symbol = entry.symbol,
        api_id = rust_string_literal(api_id),
    ))
}

pub(super) fn render_c_arg_section(arg_decls: &[String]) -> String {
    if arg_decls.is_empty() {
        return String::new();
    }
    format!("    {},\n", arg_decls.join(",\n    "))
}

pub(super) fn indent_lines(lines: &[String], indent: &str) -> String {
    if lines.is_empty() {
        return String::new();
    }
    lines
        .iter()
        .map(|line| {
            line.lines()
                .map(|inner| format!("{indent}{inner}"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn c_symbol_channel(symbol: &str) -> String {
    symbol
        .strip_prefix("flare_")
        .unwrap_or(symbol)
        .strip_suffix("_json")
        .unwrap_or_else(|| symbol.strip_prefix("flare_").unwrap_or(symbol))
        .to_string()
}

pub(super) fn c_dispatch_channel_order(channel: &str) -> usize {
    match channel {
        "message_dispatch" => 0,
        "message_build" => 1,
        "conversation_dispatch" => 2,
        "media_dispatch" => 3,
        _ => 99,
    }
}

pub(super) fn render_c_json_dispatch_block(channel: &CDispatchChannel) -> String {
    if channel.channel == "message_build" {
        return format!(
            "/// C ABI: `{symbol}`\n\
             #[unsafe(no_mangle)]\n\
             pub extern \"C\" fn {symbol}(\n\
             \x20   handle: FlareHandle,\n\
             \x20   request_json: *const c_char,\n\
             \x20   context: *mut c_void,\n\
             \x20   callback: FlareResultCallback,\n\
             ) -> i32 {{\n\
             \x20   message_build_dispatch_entry(handle, request_json, context, callback)\n\
             }}\n\n",
            symbol = channel.symbol
        );
    }

    let group = &channel.runtime_group;
    let check = format!("flare_im_core_engine_bindings_runtime::{group}::is_{group}_operation");
    let dispatch = format!("flare_im_core_engine_bindings_runtime::{group}::dispatch_{group}_json");
    let api = format!("{group}_api");
    let extra = if group == "capability" {
        ", &inst.client"
    } else {
        ""
    };
    format!(
        "/// C ABI: `{symbol}`\n\
         #[unsafe(no_mangle)]\n\
         pub extern \"C\" fn {symbol}(\n\
         \x20   handle: FlareHandle,\n\
         \x20   op: *const c_char,\n\
         \x20   params_json: *const c_char,\n\
         \x20   context: *mut c_void,\n\
         \x20   callback: FlareResultCallback,\n\
         ) -> i32 {{\n\
         \x20   json_dispatch_entry(handle, op, params_json, context, callback, |inst, operation, params_json| {{\n\
         \x20       Box::pin(async move {{\n\
         \x20           let api = inst.{api}().await?;\n\
         \x20           if !{check}(&operation) {{\n\
         \x20               return Err(flare_im_core_engine_bindings_runtime::binding_operation_not_supported(&operation));\n\
         \x20           }}\n\
         \x20           {dispatch}(&api{extra}, &operation, &params_json).await\n\
         \x20       }})\n\
         \x20   }})\n\
         }}\n\n",
        symbol = channel.symbol
    )
}

pub(super) fn render_c_invoke() -> String {
    format!(
        "{header}\
         use std::ffi::{{c_char, c_void}};\n\n\
         use crate::dispatch_common::invoke_entry;\n\
         use crate::types::{{FlareHandle, FlareResultCallback}};\n\n\
         /// Universal contract invoke: `api_id` + JSON params (canonical ids from `contract/apis.json`).\n\
         #[unsafe(no_mangle)]\n\
         pub extern \"C\" fn flare_sdk_invoke_json(\n\
         \x20   handle: FlareHandle,\n\
         \x20   api_id: *const c_char,\n\
         \x20   params_json: *const c_char,\n\
         \x20   context: *mut c_void,\n\
         \x20   callback: FlareResultCallback,\n\
         ) -> i32 {{\n\
         \x20   invoke_entry(handle, api_id, params_json, context, callback)\n\
         }}\n",
        header = platform_header()
    )
}

pub(super) fn render_tauri_invoke() -> String {
    format!(
        "{header}\
         use flare_im_core_engine::serde_json::Value;\n\
         use tauri::State;\n\n\
         use crate::state::SdkState;\n\
         use flare_im_core_engine_bindings_runtime::{{\n\
         \x20   binding_response_to_value, invoke_api_id_json, request::InvokeRequestJson, sdk_error_value,\n\
         }};\n\n\
         /// Rejects with the structured error (`sdk_error_value`), never its text.\n\
         #[tauri::command(rename_all = \"camelCase\")]\n\
         pub async fn sdk_invoke_json(\n\
         \x20   state: State<'_, SdkState>,\n\
         \x20   api_id: String,\n\
         \x20   request_json: String,\n\
         ) -> Result<Value, Value> {{\n\
         \x20   let request_json = InvokeRequestJson::new(&api_id, request_json);\n\
         \x20   invoke_api_id_json(&*state, &api_id, request_json.as_str())\n\
         \x20       .await\n\
         \x20       .map(binding_response_to_value)\n\
         \x20       .map_err(|e| sdk_error_value(&e, Some(&api_id)))\n\
         }}\n",
        header = platform_header()
    )
}

pub(super) fn render_wasm_bindings() -> String {
    format!(
        "{header}\
         use wasm_bindgen::prelude::*;\n\n\
         use flare_im_core_engine_bindings_runtime::BINDING_CONTRACT_VERSION;\n\n\
         /// Contract version string for L2/L3 SDK parity checks.\n\
         #[wasm_bindgen(js_name = flareBindingContractVersion)]\n\
         pub fn flare_binding_contract_version() -> String {{\n\
         \x20   BINDING_CONTRACT_VERSION.to_string()\n\
         }}\n\n\
         /// Canonical API invoke: `api_id` from `contract/apis.json` + JSON request body.\n\
         #[cfg(feature = \"local-smoke-runtime\")]\n\
         #[wasm_bindgen(js_name = flareInvoke)]\n\
         pub fn flare_invoke(\n\
         \x20   runtime: &mut crate::smoke::FlareImWasmRuntime,\n\
         \x20   api_id: &str,\n\
         \x20   request_json: &str,\n\
         ) -> Result<JsValue, JsValue> {{\n\
         \x20   runtime.invoke(api_id, request_json)\n\
         }}\n",
        header = platform_header()
    )
}

pub(super) fn render_uniffi_invoke() -> String {
    format!(
        "{header}\
         /// UniFFI invoke placeholder - wire to `bindings_runtime::invoke_api_id_json` when session adapter exists.\n\
         pub fn invoke_contract_api(_api_id: &str, _request_json: &str) -> Result<String, String> {{\n\
         \x20   Err(\"UniFFI invoke adapter not implemented; use contract metadata only\".to_string())\n\
         }}\n",
        header = platform_header()
    )
}

pub(super) fn render_direct_invoke_route_item(route: &DirectInvokeRoute) -> String {
    let route_literal = rust_string_literal(&route.route);
    if let Some(cfg) = route.cfg_condition() {
        format!("#[cfg({cfg})]\n    {route_literal}")
    } else {
        route_literal
    }
}

pub(super) fn render_direct_invoke_route_bool_arm(route: &DirectInvokeRoute) -> String {
    let route_literal = rust_string_literal(&route.route);
    if let Some(cfg) = route.cfg_condition() {
        format!("#[cfg({cfg})]\n        {route_literal} => true,")
    } else {
        format!("        {route_literal} => true,")
    }
}

pub(super) fn render_direct_invoke_match_arm(route: &DirectInvokeRoute) -> Result<String> {
    let tail = match route.result.as_str() {
        "unit" => "Ok(BindingResponse::unit())".to_string(),
        "json" => format!(
            "dispatch_support::json({})",
            route
                .json_expr
                .as_deref()
                .unwrap_or("serde_json::to_value(())?")
                .trim()
        ),
        other => bail!(
            "direct_invoke.json route {} has unsupported result {other:?}",
            route.route
        ),
    };

    let mut out = String::new();
    if let Some(cfg) = route.cfg_condition() {
        out.push_str(&format!("        #[cfg({cfg})]\n"));
    }
    out.push_str(&format!(
        "        {} => {{\n",
        rust_string_literal(&route.route)
    ));
    if !route.skip_client {
        out.push_str("            let client = session.client();\n");
    }
    let body = route.body.trim();
    if !body.is_empty() {
        out.push_str("            ");
        out.push_str(body);
        out.push('\n');
    }
    out.push_str("            ");
    out.push_str(&tail);
    out.push('\n');
    out.push_str("        }");
    Ok(out)
}
