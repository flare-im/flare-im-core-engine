use super::*;

pub(super) fn parse_dispatch_arg(spec: &Value) -> Result<DispatchArg> {
    let values = spec
        .as_array()
        .with_context(|| format!("dispatch arg spec must be an array: {spec}"))?;
    let first = values
        .first()
        .and_then(Value::as_str)
        .context("dispatch arg spec missing name")?;
    if first == "literal" {
        let kind = values
            .get(1)
            .and_then(Value::as_str)
            .context("literal dispatch arg missing kind")?
            .to_string();
        return Ok(DispatchArg {
            name: "literal".to_string(),
            kind,
            value: values.get(2).cloned(),
            ..DispatchArg::default()
        });
    }

    let kind = values
        .get(1)
        .and_then(Value::as_str)
        .context("dispatch arg spec missing kind")?
        .to_string();
    let mut out = DispatchArg {
        name: first.to_string(),
        kind,
        ..DispatchArg::default()
    };
    if let Some(extra) = values.get(2) {
        match extra {
            Value::Object(map) => {
                out.wire = map.get("wire").and_then(Value::as_str).map(str::to_string);
                out.pass = map.get("pass").and_then(Value::as_str).map(str::to_string);
                out.default = map.get("default").and_then(Value::as_i64);
                out.min = map.get("min").and_then(Value::as_i64);
                out.value = map.get("value").cloned();
            }
            Value::Number(number) => out.default = number.as_i64(),
            Value::Bool(_) | Value::String(_) => out.value = Some(extra.clone()),
            _ => {}
        }
    }
    Ok(out)
}

pub(super) fn render_dispatch_group(group: &DispatchGroup) -> Result<String> {
    let native_ops = group
        .operations
        .iter()
        .filter(|op| op.cfg.as_deref() == Some("not(target_arch = \"wasm32\")"))
        .collect::<Vec<_>>();
    let common_ops = group
        .operations
        .iter()
        .filter(|op| op.cfg.as_deref() != Some("not(target_arch = \"wasm32\")"))
        .collect::<Vec<_>>();

    let mut lines = vec![
        dispatch_header().to_string(),
        "// Do not edit by hand.".to_string(),
        "#![allow(clippy::too_many_lines, unused_imports)]".to_string(),
        String::new(),
    ];
    lines.extend(
        dispatch_group_imports(&group.id)
            .into_iter()
            .map(str::to_string),
    );
    lines.extend([
        "use flare_im_core_engine::serde_json::{self, Value};".to_string(),
        "use flare_im_core_engine::Result;".to_string(),
        "use crate::dispatch_support::*;".to_string(),
        "use crate::{binding_operation_not_supported, BindingResponse};".to_string(),
        String::new(),
        format!("pub const {}: &[&str] = &[", group.ops_const),
    ]);
    let mut seen_ops = BTreeSet::new();
    for op in &group.operations {
        for name in operation_names(op) {
            if seen_ops.insert(name.clone()) {
                lines.push(format!("    {},", rust_string_literal(&name)));
            }
        }
    }
    lines.extend([
        "];".to_string(),
        String::new(),
        format!("pub fn {}(operation: &str) -> bool {{", group.is_fn),
        format!("    {}.contains(&operation)", group.ops_const),
        "}".to_string(),
        String::new(),
    ]);

    if !native_ops.is_empty() && group.id == "media" {
        lines.extend(render_native_dispatch_helper(group, &native_ops)?);
    }

    let value_name = if group.op_from_request {
        "request"
    } else {
        "params"
    };
    let mut sig_args = vec![format!("api: {}", group.receiver.binding)];
    for extra in &group.extra_receivers {
        let name = if group.id == "capability" && extra.name == "client" {
            "_client"
        } else {
            extra.name.as_str()
        };
        sig_args.push(format!("{name}: {}", extra.binding));
    }
    if !group.op_from_request {
        sig_args.push("operation: &str".to_string());
    }
    sig_args.push(format!("{value_name}: Value"));
    lines.push(format!("pub async fn {}(", group.dispatch_fn));
    lines.push(format!("    {},", sig_args.join(",\n    ")));
    lines.push(") -> Result<BindingResponse> {".to_string());
    if group.op_from_request {
        lines.push("    let operation = json_string(&request, \"op\")?;".to_string());
    }
    if !native_ops.is_empty() && group.id == "media" {
        let native_pattern = native_ops
            .iter()
            .map(|op| rust_string_literal(&op.op))
            .collect::<Vec<_>>()
            .join(" | ");
        lines.push("    #[cfg(not(target_arch = \"wasm32\"))]".to_string());
        lines.push(format!("    if matches!(operation, {native_pattern}) {{"));
        lines.push(format!(
            "        return {}_native_only(api, operation, params).await;",
            group.dispatch_fn
        ));
        lines.push("    }".to_string());
        lines.push(String::new());
    }
    let match_expr = if group.op_from_request {
        "operation.as_str()"
    } else {
        "operation"
    };
    lines.push(format!("    match {match_expr} {{"));
    for op in common_ops {
        append_dispatch_arm(&mut lines, group, op, render_operation_body(op, group)?);
    }
    lines.push("        _ => Err(binding_operation_not_supported(operation)),".to_string());
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.extend(render_dispatch_group_json_fn(group)?);
    Ok(lines.join("\n"))
}

pub(super) fn render_dispatch_group_json_fn(group: &DispatchGroup) -> Result<Vec<String>> {
    let json_name = if group.op_from_request {
        "request_json"
    } else {
        "params_json"
    };
    let value_name = if group.op_from_request {
        "request"
    } else {
        "params"
    };
    let mut sig_args = vec![format!("api: {}", group.receiver.binding)];
    let mut fallback_args = vec!["api".to_string()];
    for extra in &group.extra_receivers {
        sig_args.push(format!("{}: {}", extra.name, extra.binding));
        fallback_args.push(extra.name.clone());
    }
    if !group.op_from_request {
        sig_args.push("operation: &str".to_string());
        fallback_args.push("operation".to_string());
    }
    sig_args.push(format!("{json_name}: &str"));

    let mut lines = vec![
        format!("pub async fn {}_json(", group.dispatch_fn),
        format!("    {},", sig_args.join(",\n    ")),
        ") -> Result<BindingResponse> {".to_string(),
    ];
    if group.id == "capability" {
        lines.push(format!(
            "    validate_json_request_size(operation, {json_name})?;"
        ));
    }
    let mut json_arms = Vec::new();
    // A cfg-gated op takes the generic path below, which honours its cfg.
    for op in group.operations.iter().filter(|op| op.cfg.is_none()) {
        if let Some(body) = render_operation_body_json(op, group)? {
            append_dispatch_arm(&mut json_arms, group, op, body);
        }
    }
    if json_arms.is_empty() {
        lines.push(format!(
            "    let {value_name} = dispatch_params_from_json({json_name})?;"
        ));
        fallback_args.push(value_name.to_string());
        lines.push(format!(
            "    {}({}).await",
            group.dispatch_fn,
            fallback_args.join(", ")
        ));
        lines.push("}".to_string());
        lines.push(String::new());
        return Ok(lines);
    }
    if group.op_from_request {
        lines.push(format!(
            "    let operation = dispatch_operation_from_json({json_name})?;"
        ));
    }
    let match_expr = if group.op_from_request {
        "operation.as_str()"
    } else {
        "operation"
    };
    lines.push(format!("    match {match_expr} {{"));
    lines.extend(json_arms);
    lines.push("        _ => {".to_string());
    lines.push(format!(
        "            let {value_name} = dispatch_params_from_json({json_name})?;"
    ));
    fallback_args.push(value_name.to_string());
    lines.push(format!(
        "            {}({}).await",
        group.dispatch_fn,
        fallback_args.join(", ")
    ));
    lines.push("        }".to_string());
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    Ok(lines)
}

fn append_dispatch_arm(
    lines: &mut Vec<String>,
    group: &DispatchGroup,
    operation: &DispatchOperation,
    body: Vec<String>,
) {
    // Message builds, sends and edits have large futures. Keep them off the
    // common dispatcher frame even when this call chooses a small operation.
    let (open, close) = if matches!(group.id.as_str(), "message" | "message_build") {
        ("pin_dispatch(|| async move {", "        }).await,")
    } else {
        ("{", "        }")
    };
    lines.push(format!("        {} => {open}", op_patterns(operation)));
    lines.extend(body);
    lines.push(close.to_string());
}

pub(super) fn dispatch_group_imports(group_id: &str) -> Vec<&'static str> {
    match group_id {
        "message" => vec![
            "use flare_im_core_engine::client::api::MessageApi;",
            "use flare_im_core_engine::model::MessageSearchQuery;",
        ],
        "message_build" => vec![
            "use std::sync::Arc;",
            "use flare_im_core_engine::client::api::MessageBuildApi;",
        ],
        "conversation" => vec![
            "use flare_im_core_engine::client::api::ConversationApi;",
            "use flare_im_core_engine::model::{BootstrapHomeTimelineRequest, ConversationListQuery, OpenConversationTimelineRequest};",
        ],
        "media" => vec!["use flare_im_core_engine::client::api::MediaApi;"],
        "capability" => vec![
            "use std::sync::Arc;",
            "use flare_im_core_engine::client::api::CapabilityApi;",
            "use flare_im_core_engine::client::IMClient;",
        ],
        _ => Vec::new(),
    }
}

pub(super) fn render_native_dispatch_helper(
    group: &DispatchGroup,
    native_ops: &[&DispatchOperation],
) -> Result<Vec<String>> {
    let mut lines = vec![
        "#[cfg(not(target_arch = \"wasm32\"))]".to_string(),
        format!("async fn {}_native_only(", group.dispatch_fn),
        format!("    api: {},", group.receiver.binding),
        "    operation: &str,".to_string(),
        "    params: Value,".to_string(),
        ") -> Result<BindingResponse> {".to_string(),
        "    match operation {".to_string(),
    ];
    for op in native_ops {
        lines.push(format!("        {} => {{", op_patterns(op)));
        lines.extend(render_operation_body(op, group)?);
        lines.push("        }".to_string());
    }
    lines.push("        _ => Err(binding_operation_not_supported(operation)),".to_string());
    lines.push("    }".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    Ok(lines)
}

pub(super) fn operation_names(op: &DispatchOperation) -> Vec<String> {
    let mut names = vec![op.op.clone()];
    if let Some(aliases) = &op.aliases {
        names.extend(aliases.iter().cloned());
    }
    names
}

pub(super) fn op_patterns(op: &DispatchOperation) -> String {
    operation_names(op)
        .iter()
        .map(|name| rust_string_literal(name))
        .collect::<Vec<_>>()
        .join(" | ")
}

pub(super) fn render_operation_body(
    op: &DispatchOperation,
    group: &DispatchGroup,
) -> Result<Vec<String>> {
    let value_expr = if group.op_from_request {
        "&request"
    } else {
        "&params"
    };
    let mut lets = Vec::new();
    let mut call_args = Vec::new();
    for raw in &op.args {
        let arg = parse_dispatch_arg(raw)?;
        if arg.name == "literal" {
            match arg.kind.as_str() {
                "bool" => call_args.push(
                    if arg.value.as_ref().and_then(Value::as_bool).unwrap_or(false) {
                        "true"
                    } else {
                        "false"
                    }
                    .to_string(),
                ),
                "none" => call_args.push("None".to_string()),
                other => bail!("unsupported literal dispatch arg kind: {other}"),
            }
            continue;
        }
        let (let_stmt, expr) = render_dispatch_arg_extract(&arg, value_expr)?;
        if !let_stmt.is_empty() {
            lets.extend(split_let_statements(&let_stmt));
        }
        call_args.push(expr);
    }

    let mut lines = Vec::new();
    for let_line in lets {
        if !let_line.trim().is_empty() {
            lines.push(format!("            {};", let_line.trim()));
        }
    }
    let call = format!("api.{}({})", op.method, call_args.join(", "));
    match op.result.as_deref().unwrap_or("json") {
        "unit" => {
            lines.push(format!("            {call}.await?;"));
            lines.push("            Ok(BindingResponse::unit())".to_string());
        }
        "send_ack" => lines.push(format!("            json_send_ack({call}.await?)")),
        "media_cache_entry" => {
            lines.push(format!("            json_media_cache_entry({call}.await?)"))
        }
        "media_cache_watch_snapshot" | "media_cache_commit_wait" => {
            let result = op.result.as_deref().expect("matched result kind");
            lines.push(format!("            json_{result}({call}.await?)"));
        }
        "media_cache_stats" => {
            lines.push(format!("            json_media_cache_stats({call}.await?)"))
        }
        "attachment_plan" | "copyable_image" => {
            let result = op.result.as_deref().unwrap_or_default();
            lines.push(format!("            json_{result}({call}.await?)"));
        }
        "local_read" => lines.push(render_local_read(op, &call)?),
        "json_object" => {
            if op.fields.len() == 1 {
                let (key, var) = op.fields.iter().next().expect("len checked");
                lines.push(format!("            let {var} = {call}.await?;"));
                lines.push(format!(
                    "            json(serde_json::json!({{ {}: {var} }}))",
                    rust_string_literal(key)
                ));
            } else {
                lines.push(format!("            json({call}.await?)"));
            }
        }
        "json" => lines.push(format!("            json({call}.await?)")),
        other => bail!("unsupported dispatch result kind: {other}"),
    }
    Ok(lines)
}

pub(super) fn render_operation_body_json(
    op: &DispatchOperation,
    group: &DispatchGroup,
) -> Result<Option<Vec<String>>> {
    let json_expr = if group.op_from_request {
        "request_json"
    } else {
        "params_json"
    };
    let mut lets = Vec::new();
    let mut call_args = Vec::new();
    let mut used_raw_json = false;
    for raw in &op.args {
        let arg = parse_dispatch_arg(raw)?;
        if arg.name == "literal" {
            match arg.kind.as_str() {
                "bool" => call_args.push(
                    if arg.value.as_ref().and_then(Value::as_bool).unwrap_or(false) {
                        "true"
                    } else {
                        "false"
                    }
                    .to_string(),
                ),
                "none" => call_args.push("None".to_string()),
                other => bail!("unsupported literal dispatch arg kind: {other}"),
            }
            continue;
        }
        let Some((let_stmt, expr)) = render_dispatch_arg_extract_json(&arg, json_expr)? else {
            return Ok(None);
        };
        used_raw_json = true;
        if !let_stmt.is_empty() {
            lets.extend(split_let_statements(&let_stmt));
        }
        call_args.push(expr);
    }
    if !used_raw_json {
        return Ok(None);
    }

    let mut lines = Vec::new();
    for let_line in lets {
        if !let_line.trim().is_empty() {
            lines.push(format!("            {};", let_line.trim()));
        }
    }
    let call = format!("api.{}({})", op.method, call_args.join(", "));
    match op.result.as_deref().unwrap_or("json") {
        "unit" => {
            lines.push(format!("            {call}.await?;"));
            lines.push("            Ok(BindingResponse::unit())".to_string());
        }
        "send_ack" => lines.push(format!("            json_send_ack({call}.await?)")),
        "media_cache_entry" => {
            lines.push(format!("            json_media_cache_entry({call}.await?)"))
        }
        "media_cache_watch_snapshot" | "media_cache_commit_wait" => {
            let result = op.result.as_deref().expect("matched result kind");
            lines.push(format!("            json_{result}({call}.await?)"));
        }
        "media_cache_stats" => {
            lines.push(format!("            json_media_cache_stats({call}.await?)"))
        }
        "attachment_plan" | "copyable_image" => {
            let result = op.result.as_deref().unwrap_or_default();
            lines.push(format!("            json_{result}({call}.await?)"));
        }
        "local_read" => lines.push(render_local_read(op, &call)?),
        "json_object" => {
            if op.fields.len() == 1 {
                let (key, var) = op.fields.iter().next().expect("len checked");
                lines.push(format!("            let {var} = {call}.await?;"));
                lines.push(format!(
                    "            json(serde_json::json!({{ {}: {var} }}))",
                    rust_string_literal(key)
                ));
            } else {
                lines.push(format!("            json({call}.await?)"));
            }
        }
        "json" => lines.push(format!("            json({call}.await?)")),
        other => bail!("unsupported dispatch result kind: {other}"),
    }
    Ok(Some(lines))
}

pub(super) fn split_let_statements(statement: &str) -> Vec<String> {
    statement
        .split(';')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

fn render_local_read(op: &DispatchOperation, call: &str) -> Result<String> {
    if op.fields.len() != 1 || op.fields.contains_key("freshness") {
        bail!("local read {} requires one named payload field", op.op);
    }
    let field = op
        .fields
        .keys()
        .next()
        .context("missing local read field")?;
    Ok(format!(
        "            json_local_read({call}.await?, {})",
        rust_string_literal(field)
    ))
}

pub(super) fn render_dispatch_arg_extract_json(
    arg: &DispatchArg,
    json_expr: &str,
) -> Result<Option<(String, String)>> {
    let name = arg.name.as_str();
    let kind = arg.kind.as_str();

    if name == "@value"
        && let Some(ty) = kind.strip_prefix("try_from:")
    {
        return Ok(Some((
            format!("let bound_value: {ty} = from_json_str({json_expr}, \"{ty}\")?"),
            "bound_value.try_into()?".to_string(),
        )));
    }

    if name == "@value" && kind.starts_with("deserialize:") {
        let ty = kind.trim_start_matches("deserialize:");
        return Ok(Some((
            format!(
                "let bound_value: {ty} = from_json_str({}, {})?",
                json_expr,
                rust_string_literal(ty)
            ),
            "bound_value".to_string(),
        )));
    }

    let rendered = match kind {
        "im_message" => (
            String::new(),
            format!("message_from_json_str({json_expr})?"),
        ),
        _ if kind.starts_with("deserialize:") => {
            let ty = kind.trim_start_matches("deserialize:");
            let v = format!("{name}_v");
            let label = ty.replace(':', " ");
            (
                format!(
                    "let {v}: {ty} = from_json_str({}, {})?",
                    json_expr,
                    rust_string_literal(&label)
                ),
                v,
            )
        }
        "rich_doc_edit_request" => (
            String::new(),
            format!("from_json_str::<EditRichDocJson>({json_expr}, \"rich doc edit\")?.into()"),
        ),
        "rich_doc_create_request" => (
            String::new(),
            format!("from_json_str::<CreateRichDocJson>({json_expr}, \"rich doc create\")?.into()"),
        ),
        _ => return Ok(None),
    };
    Ok(Some(rendered))
}

pub(super) fn render_dispatch_arg_extract(
    arg: &DispatchArg,
    value_expr: &str,
) -> Result<(String, String)> {
    let name = arg.name.as_str();
    let kind = arg.kind.as_str();
    let key = arg.wire.clone().unwrap_or_else(|| wire_key(name));

    if name == "@value"
        && let Some(ty) = kind.strip_prefix("try_from:")
    {
        return Ok((
            format!(
                "let bound_value: {ty} = from_value({}, \"{ty}\")?",
                owned_clone_expr(value_expr)
            ),
            "bound_value.try_into()?".to_string(),
        ));
    }

    if name == "@value" && kind.starts_with("deserialize:") {
        let ty = kind.trim_start_matches("deserialize:");
        return Ok((
            format!(
                "let bound_value: {ty} = from_value({}, {})?",
                owned_clone_expr(value_expr),
                rust_string_literal(ty)
            ),
            "bound_value".to_string(),
        ));
    }

    let parsed = |parser: &str| format!("{parser}({value_expr}, {})?", rust_string_literal(&key));
    let optional = || {
        format!(
            "optional_string({value_expr}, {})",
            rust_string_literal(&key)
        )
    };
    let vector_passing = if arg.pass.as_deref() == Some("ref") {
        ArgumentPassing::Reference
    } else {
        ArgumentPassing::Value
    };
    use ArgumentPassing::{Deref, Reference, Value};
    let (suffix, expression, passing) = match kind {
        "str_ref" => ("s", parsed("json_string"), Reference),
        "conversation_id" => ("s", format!("conversation_id({value_expr})?"), Reference),
        "optional_str_ref" => ("o", optional(), Deref),
        "optional_media_reference" => {
            return Ok((
                format!("let {name}_o = optional_media_reference({value_expr})?"),
                format!("{name}_o.as_ref()"),
            ));
        }
        "optional_string" => ("o", optional(), Value),
        "string" => ("s", parsed("json_string"), Value),
        "u64" => ("v", parsed("json_u64"), Value),
        "i64" => ("v", parsed("json_i64"), Value),
        "i32" => ("v", parsed("json_i32"), Value),
        "bool" => ("v", parsed("json_bool"), Value),
        "bool_default_false" => (
            "v",
            format!("{}.unwrap_or(false)", parsed("optional_bool")),
            Value,
        ),
        "mark_type" => (
            "v",
            format!("parse_mark_type({})", parsed("json_i32")),
            Value,
        ),
        "conversation_type" => ("v", format!("conversation_type({value_expr})?"), Reference),
        "vec_string" => ("v", parsed("json_vec_string"), vector_passing),
        "vec_string_default_empty" => (
            "v",
            format!(
                "{}.unwrap_or_default()",
                parsed("optional_value::<Vec<String>>")
            ),
            vector_passing,
        ),
        "vec_im_message" => ("v", parsed("json_vec_message"), Value),
        "media_source" => ("v", parsed("media_source"), Value),
        "media_description" => ("v", format!("media_description({value_expr})?"), Value),
        "image_group_images" => ("v", format!("image_group_images({value_expr})?"), Value),
        "image_group_description" => ("v", format!("image_group_description({value_expr})"), Value),
        "image_group_metadata" => ("v", format!("image_group_metadata({value_expr})?"), Value),
        _ => return render_dispatch_arg_extract_extended(arg, value_expr, &key),
    };
    Ok(render_argument_binding(name, suffix, expression, passing))
}

enum ArgumentPassing {
    Value,
    Reference,
    Deref,
}

fn render_argument_binding(
    name: &str,
    suffix: &str,
    expression: String,
    passing: ArgumentPassing,
) -> (String, String) {
    let var = format!("{name}_{suffix}");
    let declaration = format!("let {var} = {expression}");
    let argument = match passing {
        ArgumentPassing::Value => var,
        ArgumentPassing::Reference => format!("&{var}"),
        ArgumentPassing::Deref => format!("{var}.as_deref()"),
    };
    (declaration, argument)
}

pub(super) fn render_dispatch_arg_extract_extended(
    arg: &DispatchArg,
    value_expr: &str,
    key: &str,
) -> Result<(String, String)> {
    let name = arg.name.as_str();
    let kind = arg.kind.as_str();
    if let Some(inline) = render_inline_argument(kind, name, value_expr) {
        return Ok(inline);
    }

    let parsed = |parser: &str| format!("{parser}({value_expr}, {})?", rust_string_literal(key));
    use ArgumentPassing::{Deref, Reference, Value};
    let (suffix, expression, passing) = match kind {
        "optional_vec_string" => ("v", parsed("optional_value::<Vec<String>>"), Value),
        "optional_hashmap_string" => (
            "v",
            parsed("optional_value::<std::collections::HashMap<String, String>>"),
            Value,
        ),
        "optional_built_content" => (
            "v",
            format!(
                "match {value_expr}.get(\"quotedContent\") {{\n\
             \x20   Some(v) => Some(built_content_from_value(v)?),\n\
             \x20   None => None,\n\
             }}"
            ),
            Value,
        ),
        "optional_u32" => ("v", parsed("optional_u32"), Value),
        _ if kind.starts_with("str_any:") => {
            let keys = dispatch_key_literals(kind.trim_start_matches("str_any:"));
            (
                "s",
                format!("string_any({value_expr}, &[{keys}])?"),
                Reference,
            )
        }
        _ if kind.starts_with("optional_str_any:") => {
            let keys = dispatch_key_literals(kind.trim_start_matches("optional_str_any:"));
            (
                "o",
                format!("optional_string_any({value_expr}, &[{keys}])"),
                Deref,
            )
        }
        "optional_i32_default" => {
            let default = arg.default.unwrap_or(3600);
            (
                "v",
                format!("{}.unwrap_or({default})", parsed("optional_i32")),
                Value,
            )
        }
        "i32_u32" => {
            let default = arg.default.unwrap_or(50);
            let min = arg.min.unwrap_or(1);
            (
                "v",
                format!(
                    "{}.unwrap_or({default}).max({min}) as u32",
                    parsed("optional_i32")
                ),
                Value,
            )
        }
        _ if kind.starts_with("str_ref_alt:") => {
            ("s", alternate_string_argument(kind, value_expr), Reference)
        }
        "optional_upload_options" => ("o", parsed("optional_upload_options"), Value),
        "bytes_vec" => ("v", parsed("json_bytes_vec"), Value),
        "json_object" => bail!("json_object is result-only"),
        other => bail!("unsupported dispatch arg kind: {other} for {name}"),
    };
    Ok(render_argument_binding(name, suffix, expression, passing))
}

fn render_inline_argument(kind: &str, name: &str, value_expr: &str) -> Option<(String, String)> {
    match kind {
        "im_message" => Some((String::new(), format!("message_from_params({value_expr})?"))),
        _ if kind.starts_with("deserialize:") => {
            let ty = kind.trim_start_matches("deserialize:");
            let v = format!("{name}_v");
            let label = ty.replace(':', " ");
            Some((
                format!(
                    "let {v}: {ty} = from_value({}, {})?",
                    owned_clone_expr(value_expr),
                    rust_string_literal(&label)
                ),
                v,
            ))
        }
        "rich_doc_edit_request" => Some((
            String::new(),
            format!(
                "from_value::<EditRichDocJson>({}, \"rich doc edit\")?.into()",
                owned_clone_expr(value_expr)
            ),
        )),
        "rich_doc_create_request" => Some((
            String::new(),
            format!(
                "from_value::<CreateRichDocJson>({}, \"rich doc create\")?.into()",
                owned_clone_expr(value_expr)
            ),
        )),
        "create_location_request" => Some((
            String::new(),
            format!(
                "build_create_location_request({})?",
                owned_clone_expr(value_expr)
            ),
        )),
        "user_download_request" => Some((
            String::new(),
            format!(
                "build_user_download_request({})?",
                owned_clone_expr(value_expr)
            ),
        )),
        "create_sticker_request" => Some((
            String::new(),
            format!(
                "build_create_sticker_request({})?",
                owned_clone_expr(value_expr)
            ),
        )),
        "built_content_field" => Some((
            format!(
                "let content = {value_expr}.get(\"content\").ok_or_else(|| crate::binding_invalid_parameter(\"missing content\"))?"
            ),
            "built_content_from_value(content)?".to_string(),
        )),
        "json_null_default" => {
            let base = value_expr.strip_prefix('&').unwrap_or(value_expr);
            Some((
                String::new(),
                format!("{base}.get(\"payload\").cloned().unwrap_or(serde_json::Value::Null)"),
            ))
        }
        _ => None,
    }
}

fn alternate_string_argument(kind: &str, value_expr: &str) -> String {
    let alts = kind
        .trim_start_matches("str_ref_alt:")
        .split(',')
        .map(wire_key)
        .collect::<Vec<_>>();
    let mut inner = format!(
        "json_string({value_expr}, {})",
        rust_string_literal(alts.last().map(String::as_str).unwrap_or(""))
    );
    for alt in alts.iter().rev().skip(1) {
        inner = format!(
            "json_string({value_expr}, {}).or_else(|_| {inner})",
            rust_string_literal(alt)
        );
    }
    format!("{inner}?")
}

pub(super) fn dispatch_key_literals(keys: &str) -> String {
    keys.split(',')
        .map(wire_key)
        .map(|key| rust_string_literal(&key))
        .collect::<Vec<_>>()
        .join(", ")
}
