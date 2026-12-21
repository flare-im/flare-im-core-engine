use super::*;

pub(super) fn cangjie_contract_targets(root: &Path, spec: &Value) -> Vec<GeneratedTextTarget> {
    let src_root = root.join("packages/flare-core-harmony-cangjie-sdk/src");
    let model_root = src_root.join("generated/model");
    let listener_root = src_root.join("generated/listener");
    let mut targets = Vec::new();
    for enum_value in all_spec_enums(spec) {
        let name = str_field(enum_value, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{name}.cj")),
            body: emit_cangjie_model_enum(enum_value),
        });
    }
    for model in all_spec_models(spec) {
        let name = str_field(model, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{name}.cj")),
            body: emit_cangjie_model_class(model, spec),
        });
    }
    targets.push(GeneratedTextTarget {
        path: model_root.join("README.md"),
        body: [
            "# Generated Cangjie Models",
            "",
            "One generated `.cj` file is emitted for each model and enum in `sdk-spec/models`.",
            "Collection/map payloads are represented as raw JSON strings at the bridge boundary and are serialized through the runtime JSON codec.",
        ]
        .join("\n"),
    });
    targets.push(GeneratedTextTarget {
        path: listener_root.join("Common.cj"),
        body: emit_cangjie_listener_common(),
    });
    targets.push(GeneratedTextTarget {
        path: listener_root.join("Callbacks.cj"),
        body: emit_cangjie_callbacks(spec),
    });
    for (kind, listeners) in typescript_listener_groups(spec) {
        targets.push(GeneratedTextTarget {
            path: listener_root.join(format!("{}Listener.cj", pascal_case(&kind))),
            body: emit_cangjie_listener_group(&kind, &listeners),
        });
    }
    targets.push(GeneratedTextTarget {
        path: listener_root.join("FlareImEventListener.cj"),
        body: emit_cangjie_listener_index(spec),
    });
    targets
}

fn cangjie_contract_type(type_name: &str, spec: &Value) -> String {
    match type_name {
        "String" => "String".to_string(),
        "Boolean" => "Bool".to_string(),
        "Int32" => "Int32".to_string(),
        "Int64" => "Int64".to_string(),
        "UInt32" => "UInt32".to_string(),
        "UInt64" => "UInt64".to_string(),
        "Float" | "Double" => "Float64".to_string(),
        "JsonObject" | "StringMap" | "BinaryMap" | "StringList" => "String".to_string(),
        _ if is_list_type_name(type_name) => "String".to_string(),
        _ if is_known_ts_model_type(type_name, spec) => type_name.to_string(),
        _ => "String".to_string(),
    }
}

fn cangjie_field_type(field: &Value, spec: &Value) -> String {
    let ty = cangjie_contract_type(str_field(field, "type"), spec);
    if contract_field_required(field) {
        ty
    } else {
        format!("?{ty}")
    }
}

fn emit_cangjie_model_enum(enum_value: &Value) -> String {
    let name = str_field(enum_value, "name");
    let mut lines = vec![
        format!(
            "package flare_core_harmony_cangjie_sdk.model.{}",
            model_package_suffix(name)
        ),
        String::new(),
        "// GENERATED. Do not edit by hand.".to_string(),
        format!("// {}", str_field(enum_value, "description")),
        format!("public enum {name} {{"),
    ];
    for value in child_arr(enum_value, "values")
        .iter()
        .filter_map(Value::as_str)
    {
        lines.push(format!("    | {}", pascal_case(value)));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_cangjie_model_class(model: &Value, spec: &Value) -> String {
    let name = str_field(model, "name");
    let mut lines = vec![
        format!(
            "package flare_core_harmony_cangjie_sdk.model.{}",
            model_package_suffix(name)
        ),
        String::new(),
        "// GENERATED. Do not edit by hand.".to_string(),
        "// Collection/map payloads are represented as raw JSON strings at the bridge boundary."
            .to_string(),
        format!("// {}", str_field(model, "description")),
        format!("public class {name} {{"),
    ];
    let imports: std::collections::BTreeSet<_> = child_arr(model, "fields")
        .iter()
        .map(|field| str_field(field, "type"))
        .filter(|ty| {
            is_known_ts_model_type(ty, spec)
                && cangjie_contract_type(ty, spec) == *ty
                && model_package_suffix(ty) != model_package_suffix(name)
        })
        .map(|ty| {
            format!(
                "import flare_core_harmony_cangjie_sdk.model.{}.{ty}",
                model_package_suffix(ty)
            )
        })
        .collect();
    if !imports.is_empty() {
        lines.splice(
            2..2,
            imports.into_iter().chain(std::iter::once(String::new())),
        );
    }
    for field in child_arr(model, "fields") {
        let optional = if contract_field_required(field) {
            ""
        } else {
            "Optional. "
        };
        lines.push(format!(
            "    // wire: `{}`. {optional}{}",
            str_field(field, "wireName"),
            str_field(field, "description")
        ));
        lines.push(format!(
            "    public let {}: {}",
            cangjie_field_name(str_field(field, "name")),
            cangjie_field_type(field, spec)
        ));
    }
    let params = child_arr(model, "fields")
        .iter()
        .map(|field| {
            let default = if !contract_field_required(field)
                && field.pointer("/cangjie/default") == Some(&Value::Null)
            {
                " = None"
            } else {
                ""
            };
            format!(
                "{}!: {}{default}",
                cangjie_field_name(str_field(field, "name")),
                cangjie_field_type(field, spec)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    lines.extend([String::new(), format!("    public init({params}) {{")]);
    for field in child_arr(model, "fields") {
        let name = cangjie_field_name(str_field(field, "name"));
        lines.push(format!("        this.{name} = {name}"));
    }
    lines.extend(["    }".to_string(), "}".to_string()]);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cangjie_save_message_media_keeps_its_old_named_constructor_arguments() {
        let root = crate::context::workspace_root().unwrap();
        let spec = crate::spec_model::load_expanded_client_spec(&root).unwrap();
        let model = crate::spec_query::find_model(&spec, "SaveMessageMediaRequest").unwrap();
        let generated = emit_cangjie_model_class(model, &spec);
        assert!(generated.lines().any(|line| {
            line.trim() == "public init(messageId!: String, imageIndex!: ?UInt32, targetDirectory!: ?String = None) {"
        }));
    }
}

fn emit_cangjie_listener_common() -> String {
    [
        "package flare_core_harmony_cangjie_sdk.listener",
        "",
        "import flare_core_harmony_cangjie_sdk.model.*",
        "",
        "// GENERATED. Do not edit by hand.",
        "public interface EventSubscription {",
        "    prop id: String",
        "    func unsubscribe(): Unit",
        "}",
    ]
    .join("\n")
}

fn emit_cangjie_callbacks(spec: &Value) -> String {
    let payloads = listener_payloads(spec);
    let mut lines = vec![
        "package flare_core_harmony_cangjie_sdk.listener".to_string(),
        String::new(),
        "import flare_core_harmony_cangjie_sdk.model.*".to_string(),
        String::new(),
        "// GENERATED. Do not edit by hand.".to_string(),
    ];
    for payload in payloads {
        lines.extend([
            format!("public interface {payload}Callback {{"),
            format!("    func handle(event: {payload}): Unit"),
            "}".to_string(),
            String::new(),
        ]);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

fn emit_cangjie_listener_group(kind: &str, listeners: &[&Value]) -> String {
    let mut lines = vec![
        "package flare_core_harmony_cangjie_sdk.listener".to_string(),
        String::new(),
        "import flare_core_harmony_cangjie_sdk.model.*".to_string(),
        String::new(),
        "// GENERATED. Do not edit by hand.".to_string(),
        format!("// {} listener callbacks.", pascal_case(kind)),
        format!("public interface {} {{", listener_interface_name(kind)),
    ];
    for listener in listeners {
        lines.push(format!("    // {}", str_field(listener, "description")));
        lines.push(format!(
            "    func {}(event: {}): Unit",
            str_field(listener, "name"),
            str_field(listener, "payload")
        ));
    }
    if kind == "message" {
        lines.extend([
            "}".to_string(),
            String::new(),
            "// Direct callback for `messages.sendMessage(request, callback)` progress and terminal states.".to_string(),
            "public interface MessageSendCallback {".to_string(),
            "    // Message upload or send progress changed.".to_string(),
            "    func onProgress(event: ProgressEvent): Unit".to_string(),
            "    // Message send completed successfully.".to_string(),
            "    func onSuccess(event: MessageSendAckEvent): Unit".to_string(),
            "    // Message send failed.".to_string(),
            "    func onFailure(event: MessageSendFailedEvent): Unit".to_string(),
        ]);
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_cangjie_listener_index(spec: &Value) -> String {
    let mut lines = vec![
        "package flare_core_harmony_cangjie_sdk.listener".to_string(),
        String::new(),
        "import flare_core_harmony_cangjie_sdk.model.*".to_string(),
        String::new(),
        "// GENERATED. Do not edit by hand.".to_string(),
        "// Optional callback surface for apps that prefer one listener object.".to_string(),
        "public interface FlareImEventListener {".to_string(),
    ];
    for listener in child_arr(spec, "listeners") {
        lines.push(format!("    // {}", str_field(listener, "description")));
        lines.push(format!(
            "    func {}(event: {}): Unit",
            str_field(listener, "name"),
            str_field(listener, "payload")
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}
