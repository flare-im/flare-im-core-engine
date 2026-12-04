use super::*;

fn ts_enum_wire_order_name(enum_name: &str) -> String {
    format!("{}_WIRE_ORDER", snake_case(enum_name).to_ascii_uppercase())
}

fn ts_enum_wire_values_name(enum_name: &str) -> String {
    format!("{}_WIRE_VALUES", snake_case(enum_name).to_ascii_uppercase())
}

fn ts_enum_table_name(enum_name: &str) -> String {
    if matches!(
        enum_name,
        "ConversationType" | "TimelineSyncState" | "MessageContentType"
    ) {
        ts_enum_wire_values_name(enum_name)
    } else {
        ts_enum_wire_order_name(enum_name)
    }
}

fn ts_enum_wire_order_values(enum_value: &Value) -> String {
    let name = str_field(enum_value, "name");
    child_arr(enum_value, "values")
        .iter()
        .filter_map(Value::as_str)
        .map(|value| format!("{name}.{}", pascal_case(value)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn ts_enum_wire_index_expr(
    enum_name: &str,
    access: &str,
    enums: &BTreeMap<String, &Value>,
) -> String {
    let _ = enums
        .get(enum_name)
        .unwrap_or_else(|| panic!("missing enum {enum_name}"));
    access.to_string()
}

fn ts_build_wire_object_lines(
    model: &Value,
    receiver: &str,
    indent: &str,
    spec: &Value,
    enums: &BTreeMap<String, &Value>,
) -> Vec<String> {
    let model_names = spec_model_names(spec);
    let mut lines = Vec::new();
    for field in child_arr(model, "fields") {
        let name = str_field(field, "name");
        let wire = str_field(field, "wireName");
        let type_name = str_field(field, "type");
        let required = field
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let default_literal = ts_field_default_literal(field);
        let access = format!("{receiver}.{name}");
        if enums.contains_key(type_name) {
            let wire_expr = ts_enum_wire_index_expr(type_name, &access, enums);
            if required {
                lines.push(format!("{indent}{wire}: {wire_expr},"));
            } else if let Some(default_literal) = default_literal.as_ref() {
                lines.push(format!("{indent}{wire}: {wire_expr} ?? {default_literal},"));
            } else {
                lines.push(format!(
                    "{indent}...({access} !== undefined ? {{ {wire}: {wire_expr} }} : {{}}),"
                ));
            }
        } else if matches!(
            type_name,
            "String" | "Boolean" | "Int32" | "Int64" | "UInt32" | "UInt64" | "Float" | "Double"
        ) {
            if required || type_name == "Boolean" {
                if required {
                    lines.push(format!("{indent}{wire}: {access},"));
                } else if let Some(default_literal) = default_literal.as_ref() {
                    lines.push(format!("{indent}{wire}: {access} ?? {default_literal},"));
                } else {
                    lines.push(format!("{indent}{wire}: {access},"));
                }
            } else if let Some(default_literal) = default_literal.as_ref() {
                lines.push(format!("{indent}{wire}: {access} ?? {default_literal},"));
            } else {
                lines.push(format!(
                    "{indent}...({access} !== undefined ? {{ {wire}: {access} }} : {{}}),"
                ));
            }
        } else if matches!(type_name, "JsonObject" | "StringMap") {
            lines.push(format!("{indent}{wire}: {access},"));
        } else if is_list_type_name(type_name) {
            let inner = list_inner_type_name(type_name);
            let list_source = if default_literal.as_deref() == Some("[]") {
                format!("({access} ?? [])")
            } else {
                access.to_string()
            };
            // 枚举与标量都直接透传，无需 map 转换 —— 合并同体分支。
            let value_expr = if enums.contains_key(inner)
                || matches!(
                    inner,
                    "String" | "Int32" | "Int64" | "UInt32" | "UInt64" | "Float" | "Double"
                ) {
                list_source.clone()
            } else {
                let map_fn = ts_model_to_map_fn(inner);
                format!("{list_source}.map((item) => {map_fn}(item))")
            };
            // 必填、或虽可选但有默认值 —— 两种情况都无条件输出该字段。
            if required || default_literal.is_some() {
                lines.push(format!("{indent}{wire}: {value_expr},"));
            } else {
                lines.push(format!(
                    "{indent}...({access} !== undefined ? {{ {wire}: {value_expr} }} : {{}}),"
                ));
            }
        } else if type_name == "MessageContent" {
            if required {
                lines.push(format!(
                    "{indent}{wire}: messageContentToWireMap({access}),"
                ));
            } else {
                lines.push(format!(
                    "{indent}...({access} !== undefined ? {{ {wire}: messageContentToWireMap({access}) }} : {{}}),"
                ));
            }
        } else if model_names.contains(type_name) {
            let map_fn = ts_model_to_map_fn(type_name);
            if required {
                lines.push(format!("{indent}{wire}: {map_fn}({access}),"));
            } else {
                lines.push(format!(
                    "{indent}...({access} !== undefined ? {{ {wire}: {map_fn}({access}) }} : {{}}),"
                ));
            }
        } else if type_name == "ImageGroupContentPayload" {
            lines.extend(ts_image_group_fields(receiver, indent));
        } else if type_name == "ForwardSourceMessageList" {
            lines.extend(ts_forward_source_fields(&access, indent));
        }
    }
    lines
}

fn ts_image_group_fields(receiver: &str, indent: &str) -> [String; 8] {
    [
        format!("{indent}images: {receiver}.payload.images.map((item) => ({{"),
        format!("{indent}  source: mediaSourceToMap(item.source),"),
        format!("{indent}  ...(item.url !== undefined ? {{ url: item.url }} : {{}}),"),
        format!("{indent}  ...(item.title !== undefined ? {{ title: item.title }} : {{}}),"),
        format!("{indent}  ...(item.width !== undefined ? {{ width: item.width }} : {{}}),"),
        format!("{indent}  ...(item.height !== undefined ? {{ height: item.height }} : {{}}),"),
        format!("{indent}}})),"),
        format!(
            "{indent}...({receiver}.payload.title !== undefined ? {{ title: {receiver}.payload.title }} : {{}}),"
        ),
    ]
}

fn ts_forward_source_fields(access: &str, indent: &str) -> [String; 6] {
    [
        format!("{indent}sourceMessages: {access}.map((item) => ({{"),
        format!("{indent}  sourceMessageId: item.sourceMessageId,"),
        format!(
            "{indent}  ...(item.sourceConversationId !== undefined ? {{ sourceConversationId: item.sourceConversationId }} : {{}}),"
        ),
        format!(
            "{indent}  ...(item.sourceSenderId !== undefined ? {{ sourceSenderId: item.sourceSenderId }} : {{}}),"
        ),
        format!(
            "{indent}  ...(item.plainText !== undefined ? {{ plainText: item.plainText }} : {{}}),"
        ),
        format!("{indent}}})),"),
    ]
}

fn ts_field_default_literal(field: &Value) -> Option<String> {
    field.get("default").and_then(|value| match value {
        Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) | Value::Null => {
            serde_json::to_string(value).ok()
        }
        Value::Object(_) => None,
    })
}

fn emit_typescript_enum_wire_orders(spec: &Value) -> String {
    all_spec_enums(spec)
        .into_iter()
        .filter(|enum_value| str_field(enum_value, "name") != "MessageBuildOp")
        // Only the `_WIRE_VALUES` arrays are consumed (decode-time membership checks).
        // The `_WIRE_ORDER` arrays existed solely for `enumWireIndex`, which is dead
        // (the wire boundary is identity camelCase JSON); skip emitting them.
        .filter(|enum_value| {
            let name = str_field(enum_value, "name");
            ts_enum_table_name(name) != ts_enum_wire_order_name(name)
        })
        .map(|enum_value| {
            let name = str_field(enum_value, "name");
            format!(
                "const {}: {name}[] = [{}];",
                ts_enum_table_name(name),
                ts_enum_wire_order_values(enum_value)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn emit_typescript_model_to_map_functions(spec: &Value) -> String {
    let enums = spec_enum_map(spec);
    let mut blocks = vec![
        "export function messageContentToWireMap(request: MessageContent): Record<string, unknown> {\n  const out: Record<string, unknown> = {\n    contentType: request.contentType,\n    ...request.data,\n  };\n  if (request.contentType === MessageContentType.Text && out.mentions === undefined) {\n    out.mentions = [];\n  }\n  return out;\n}".to_string(),
    ];
    for model in all_spec_models(spec) {
        let name = str_field(model, "name");
        if matches!(name, "Message" | "SendMessageRequest") {
            continue;
        }
        let fn_name = ts_model_to_map_fn(name);
        let field_lines = ts_build_wire_object_lines(model, "request", "  ", spec, &enums);
        if field_lines.is_empty() {
            blocks.push(format!(
                "export function {fn_name}(request: {name}): Record<string, unknown> {{ return {{}}; }}"
            ));
        } else {
            let mut lines = vec![
                format!("export function {fn_name}(request: {name}): Record<string, unknown> {{"),
                "  return {".to_string(),
            ];
            lines.extend(field_lines);
            lines.extend(["  };".to_string(), "}".to_string()]);
            blocks.push(lines.join("\n"));
        }
    }
    blocks.join("\n\n")
}

fn emit_typescript_wire_codec_header(spec: &Value) -> String {
    let imports = all_spec_models(spec)
        .into_iter()
        .map(|model| str_field(model, "name").to_string())
        .chain(
            all_spec_enums(spec)
                .into_iter()
                .map(|enum_value| str_field(enum_value, "name").to_string()),
        )
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(",\n  ");
    format!(
        "// GENERATED. Do not edit by hand.\nimport {{ FlareSdkException }} from '../../bridge/flareSdkException';\nimport {{\n  {imports},\n}} from '../../model';\nimport {{\n  boolValue, field, intValue, listOfMaps, mediaSourceFromJson, recordValue,\n  requiredIntField, requiredListOfMaps, requiredStringField, requiredStringList,\n  requiredStringMap, stringValue,\n}} from './wire-value';\n"
    )
}

fn typescript_wire_codec_footer() -> Result<&'static str> {
    // Footer stays identity-only at the wire boundary; no response key normalization.
    let template = include_str!("../../../templates/typescript-adapter/codec/wireCodec.ts");
    let marker = "\n\nexport function sendMessageRequestToMap";
    let index = template
        .find(marker)
        .context("TypeScript wireCodec template missing footer marker")?;
    Ok(&template[index..])
}

pub(super) fn emit_typescript_wire_codec(spec: &Value) -> Result<String> {
    Ok([
        emit_typescript_wire_codec_header(spec),
        "export * from './coreResponses';".to_string(),
        "export * from './wire-value';".to_string(),
        emit_typescript_enum_wire_orders(spec),
        String::new(),
        emit_typescript_model_to_map_functions(spec),
        typescript_wire_codec_footer()?.to_string(),
    ]
    .join("\n\n"))
}
