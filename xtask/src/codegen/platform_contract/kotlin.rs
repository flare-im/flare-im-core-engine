use super::*;

pub(super) fn kotlin_contract_targets(
    root: &Path,
    spec: &Value,
    event_codes: &[EventCodeEntry],
) -> Vec<GeneratedTextTarget> {
    let src_root = root.join("packages/flare-core-android-sdk/src/main/kotlin/com/flare/im");
    let model_root = src_root.join("generated/model");
    let listener_root = src_root.join("generated/listener");
    let callback_root = src_root.join("generated/callback");
    let mut targets = Vec::new();
    for enum_value in all_spec_enums(spec) {
        let name = str_field(enum_value, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{name}.kt")),
            body: emit_kotlin_model_enum(enum_value),
        });
    }
    for model in all_spec_models(spec) {
        let name = str_field(model, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{name}.kt")),
            body: emit_kotlin_model_class(model, spec),
        });
    }
    targets.push(GeneratedTextTarget {
        path: model_root.join("catalog/MessageBuildCatalog.kt"),
        body: emit_kotlin_message_build_catalog(spec),
    });
    targets.push(GeneratedTextTarget {
        path: model_root.join("event/EventCode.kt"),
        body: emit_kotlin_event_code(event_codes),
    });
    for (kind, listeners) in typescript_listener_groups(spec) {
        targets.push(GeneratedTextTarget {
            path: listener_root.join(format!("{}Listener.kt", pascal_case(&kind))),
            body: emit_kotlin_listener_group(&kind, &listeners, spec),
        });
    }
    targets.push(GeneratedTextTarget {
        path: listener_root.join("Common.kt"),
        body: emit_kotlin_listener_common(),
    });
    targets.push(GeneratedTextTarget {
        path: listener_root.join("FlareImEventListener.kt"),
        body: emit_kotlin_listener_index(spec),
    });
    targets.push(GeneratedTextTarget {
        path: callback_root.join("MessageSendCallback.kt"),
        body: emit_kotlin_message_send_callback(spec),
    });
    targets
}

fn emit_kotlin_event_code(event_codes: &[EventCodeEntry]) -> String {
    let mut lines = vec![
        "package com.flare.im.model.event".to_string(),
        String::new(),
        "/** GENERATED. Do not edit by hand. */".to_string(),
        "object EventCode {".to_string(),
    ];
    for entry in event_codes {
        lines.push(format!(
            "    const val {}: Int = {}",
            event_code_const_name(entry),
            entry.code
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn kotlin_contract_type(type_name: &str, spec: &Value) -> String {
    match type_name {
        "String" => "String".to_string(),
        "Boolean" => "Boolean".to_string(),
        "Int32" | "UInt32" => "Int".to_string(),
        "Int64" | "UInt64" => "Long".to_string(),
        "Float" | "Double" => "Double".to_string(),
        "JsonObject" => "Map<String, Any?>".to_string(),
        "StringMap" => "Map<String, String>".to_string(),
        "BinaryMap" => "Map<String, ByteArray>".to_string(),
        "StringList" => "List<String>".to_string(),
        _ if is_list_type_name(type_name) => {
            let inner = list_inner_type_name(type_name);
            format!("List<{}>", kotlin_contract_type(inner, spec))
        }
        _ if is_known_ts_model_type(type_name, spec) => type_name.to_string(),
        _ => "Map<String, Any?>".to_string(),
    }
}

fn kotlin_field_type(field: &Value, spec: &Value) -> String {
    let mut ty = kotlin_contract_type(str_field(field, "type"), spec);
    if !contract_field_required(field) {
        ty.push('?');
    }
    ty
}

fn kotlin_default_value(type_name: &str) -> Option<&'static str> {
    match type_name {
        "String" => Some("\"\""),
        "Boolean" => Some("false"),
        "Int32" | "UInt32" => Some("0"),
        "Int64" | "UInt64" => Some("0L"),
        "Float" | "Double" => Some("0.0"),
        "JsonObject" | "StringMap" | "BinaryMap" => Some("emptyMap()"),
        "StringList" => Some("emptyList()"),
        _ if is_list_type_name(type_name) => Some("emptyList()"),
        _ => None,
    }
}

fn kotlin_model_imports(model: &Value, spec: &Value) -> Vec<String> {
    let suffixes = contract_type_suffixes(spec);
    let current_suffix = model_package_suffix(str_field(model, "name"));
    contract_model_dependency_names(model, spec)
        .into_iter()
        .filter_map(|name| {
            let dep_suffix = suffixes.get(&name)?;
            if dep_suffix == current_suffix {
                None
            } else {
                Some(format!("import com.flare.im.model.{dep_suffix}.{name}"))
            }
        })
        .collect()
}

fn emit_kotlin_model_enum(enum_value: &Value) -> String {
    let name = str_field(enum_value, "name");
    let values = child_arr(enum_value, "values")
        .iter()
        .filter_map(Value::as_str)
        .map(screaming_snake)
        .collect::<Vec<_>>()
        .join(", ");
    [
        format!("package com.flare.im.model.{}", model_package_suffix(name)),
        String::new(),
        "/** GENERATED. Do not edit by hand. */".to_string(),
        format!("/** {} */", str_field(enum_value, "description")),
        format!("enum class {name} {{ {values} }}"),
    ]
    .join("\n")
}

fn kotlin_property_name(name: &str) -> String {
    if matches!(
        name,
        "as" | "break"
            | "class"
            | "continue"
            | "do"
            | "else"
            | "false"
            | "for"
            | "fun"
            | "if"
            | "in"
            | "interface"
            | "is"
            | "null"
            | "object"
            | "package"
            | "return"
            | "super"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typealias"
            | "typeof"
            | "val"
            | "var"
            | "when"
            | "while"
    ) {
        format!("`{name}`")
    } else {
        name.to_string()
    }
}

fn emit_kotlin_model_class(model: &Value, spec: &Value) -> String {
    let name = str_field(model, "name");
    let mut lines = vec![
        format!("package com.flare.im.model.{}", model_package_suffix(name)),
        String::new(),
    ];
    lines.extend(kotlin_model_imports(model, spec));
    if lines.last().is_some_and(|line| !line.is_empty()) {
        lines.push(String::new());
    }
    lines.extend([
        "/** GENERATED. Do not edit by hand. */".to_string(),
        format!("/** {} */", str_field(model, "description")),
    ]);
    // data class 至少要一个参数。
    if child_arr(model, "fields").is_empty() {
        lines.push(format!("class {name}"));
        return lines.join("\n");
    }
    lines.push(format!("data class {name}("));
    for field in child_arr(model, "fields") {
        lines.push(format!(
            "    /** wire: `{}`. {} */",
            str_field(field, "wireName"),
            str_field(field, "description")
        ));
        let default = if !contract_field_required(field) {
            " = null".to_string()
        } else if field["default"] == true {
            " = true".to_string()
        } else {
            kotlin_default_value(str_field(field, "type"))
                .map(|value| format!(" = {value}"))
                .unwrap_or_default()
        };
        lines.push(format!(
            "    val {}: {}{},",
            kotlin_property_name(str_field(field, "name")),
            kotlin_field_type(field, spec),
            default
        ));
    }
    match crate::codegen::redaction::kotlin_to_string(name, &redaction_fields(model)) {
        Some(to_string) => lines.extend([") {".to_string(), to_string, "}".to_string()]),
        None => lines.push(")".to_string()),
    }
    lines.join("\n")
}

fn emit_kotlin_message_build_catalog(spec: &Value) -> String {
    let mut lines = vec![
        "package com.flare.im.model.catalog".to_string(),
        String::new(),
        "import com.flare.im.model.common.enums.MessageContentType".to_string(),
        String::new(),
        "/** GENERATED. Do not edit by hand. */".to_string(),
        "/** All supported quick-build operations for MessageBuilderApi. */".to_string(),
        "val MESSAGE_BUILD_CATALOG: List<MessageBuildCatalogEntry> = listOf(".to_string(),
    ];
    for entry in child_arr(
        spec.get("messageBuildCatalog").unwrap_or(&Value::Null),
        "entries",
    ) {
        lines.push(format!(
            "    MessageBuildCatalogEntry(op = MessageBuildOp.{}, method = {}, requestType = {}, contentType = MessageContentType.{}, messageType = {}, summary = {}, stability = {}),",
            screaming_snake(str_field(entry, "op")),
            json_quote(str_field(entry, "method")),
            json_quote(str_field(entry, "request")),
            screaming_snake(str_field(entry, "contentType")),
            entry.get("messageType").and_then(Value::as_i64).unwrap_or_default(),
            json_quote(str_field(entry, "summary")),
            json_quote(entry.get("stability").and_then(Value::as_str).unwrap_or("stable")),
        ));
    }
    lines.push(")".to_string());
    lines.join("\n")
}

fn emit_kotlin_listener_common() -> String {
    [
        "package com.flare.im.listener",
        "",
        "/** GENERATED. Do not edit by hand. */",
        "typealias EventCallback<T> = (T) -> Unit",
        "",
        "/** Disposable local listener registration returned by high-level `on*` APIs. */",
        "interface EventSubscription {",
        "    val id: Any",
        "    fun unsubscribe()",
        "}",
    ]
    .join("\n")
}

fn emit_kotlin_listener_group(kind: &str, listeners: &[&Value], spec: &Value) -> String {
    let mut lines = vec!["package com.flare.im.listener".to_string(), String::new()];
    lines.extend(kotlin_model_package_imports(spec));
    lines.extend([
        String::new(),
        "/** GENERATED. Do not edit by hand. */".to_string(),
        format!("/** {} listener callbacks. */", pascal_case(kind)),
        format!("interface {} {{", listener_interface_name(kind)),
    ]);
    for listener in listeners {
        lines.push(format!("    /** {} */", str_field(listener, "description")));
        lines.push(format!(
            "    fun {}(event: {}) {{}}",
            str_field(listener, "name"),
            str_field(listener, "payload")
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_kotlin_listener_index(spec: &Value) -> String {
    let groups = typescript_listener_groups(spec);
    [
        "package com.flare.im.listener".to_string(),
        String::new(),
        "/** GENERATED. Do not edit by hand. */".to_string(),
        "/** Optional callback surface for apps that prefer one listener object. */".to_string(),
        format!(
            "interface FlareImEventListener : {} {{}}",
            groups
                .keys()
                .map(|kind| listener_interface_name(kind))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ]
    .join("\n")
}

fn emit_kotlin_message_send_callback(spec: &Value) -> String {
    let mut lines = vec!["package com.flare.im.callback".to_string(), String::new()];
    lines.extend(kotlin_model_package_imports(spec));
    lines.extend([
        String::new(),
        "/** GENERATED. Do not edit by hand. */".to_string(),
        "/** Direct callback for `messages.sendMessage(request, callback)` progress and terminal states. */".to_string(),
        "interface MessageSendCallback {".to_string(),
        "    /** Message upload or send progress changed. */".to_string(),
        "    fun onProgress(event: ProgressEvent) {}".to_string(),
        "    /** Message send completed successfully. */".to_string(),
        "    fun onSuccess(event: MessageSendAckEvent) {}".to_string(),
        "    /** Message send failed. */".to_string(),
        "    fun onFailure(event: MessageSendFailedEvent) {}".to_string(),
        "}".to_string(),
    ]);
    lines.join("\n")
}
