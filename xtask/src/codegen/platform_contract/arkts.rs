use super::*;

pub(super) fn arkts_contract_targets(root: &Path, spec: &Value) -> Vec<GeneratedTextTarget> {
    let src_root = root.join("packages/flare-core-harmony-arkts-sdk/src/main/ets");
    let model_root = src_root.join("generated/model");
    let listener_root = src_root.join("generated/listener");
    let mut targets = Vec::new();
    for enum_value in all_spec_enums(spec) {
        let name = str_field(enum_value, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{}.ets", snake_case(name))),
            body: emit_arkts_model_enum(enum_value),
        });
    }
    for model in all_spec_models(spec) {
        let name = str_field(model, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{}.ets", snake_case(name))),
            body: emit_arkts_model_interface(model, spec),
        });
    }
    targets.push(GeneratedTextTarget {
        path: model_root.join("index.ets"),
        body: emit_arkts_model_index(spec),
    });
    targets.push(GeneratedTextTarget {
        path: listener_root.join("common.ets"),
        body: emit_arkts_listener_common(),
    });
    for (kind, listeners) in typescript_listener_groups(spec) {
        targets.push(GeneratedTextTarget {
            path: listener_root.join(format!("{kind}.ets")),
            body: emit_arkts_listener_group(&kind, &listeners),
        });
    }
    targets.push(GeneratedTextTarget {
        path: listener_root.join("index.ets"),
        body: emit_arkts_listener_index(spec),
    });
    targets
}

fn arkts_contract_type(type_name: &str, spec: &Value) -> String {
    match type_name {
        "String" => "string".to_string(),
        "Boolean" => "boolean".to_string(),
        "Int32" | "Int64" | "UInt32" | "UInt64" | "Float" | "Double" => "number".to_string(),
        "JsonObject" => "Record<string, Object>".to_string(),
        "StringMap" => "Record<string, string>".to_string(),
        "BinaryMap" => "Record<string, Array<number>>".to_string(),
        "StringList" => "Array<string>".to_string(),
        _ if is_list_type_name(type_name) => {
            let inner = list_inner_type_name(type_name);
            format!("Array<{}>", arkts_contract_type(inner, spec))
        }
        _ if is_known_ts_model_type(type_name, spec) => type_name.to_string(),
        _ => "Record<string, Object>".to_string(),
    }
}

fn arkts_model_imports(model: &Value, spec: &Value) -> Vec<String> {
    let suffixes = contract_type_suffixes(spec);
    let current_suffix = model_package_suffix(str_field(model, "name"));
    contract_model_dependency_names(model, spec)
        .into_iter()
        .filter_map(|name| {
            let dep_suffix = suffixes.get(&name)?;
            let file = snake_case(&name);
            let mut rel = relative_contract_path(current_suffix, dep_suffix, &file);
            if !rel.starts_with("..") {
                rel = format!("./{rel}");
            }
            Some(format!("import {{ {name} }} from '{rel}';"))
        })
        .collect()
}

fn emit_arkts_model_enum(enum_value: &Value) -> String {
    let name = str_field(enum_value, "name");
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        format!("/** {} */", str_field(enum_value, "description")),
        format!("export enum {name} {{"),
    ];
    for value in child_arr(enum_value, "values")
        .iter()
        .filter_map(Value::as_str)
    {
        lines.push(format!("  {} = {},", pascal_case(value), json_quote(value)));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_arkts_model_interface(model: &Value, spec: &Value) -> String {
    let mut lines = vec!["// GENERATED. Do not edit by hand.".to_string()];
    lines.extend(arkts_model_imports(model, spec));
    lines.extend([
        String::new(),
        format!("/** {} */", str_field(model, "description")),
        format!("export interface {} {{", str_field(model, "name")),
    ]);
    for field in child_arr(model, "fields") {
        let optional = if contract_field_required(field) {
            ""
        } else {
            "?"
        };
        lines.push(format!(
            "  /** wire: `{}`. {} */",
            str_field(field, "wireName"),
            str_field(field, "description")
        ));
        lines.push(format!(
            "  {}{}: {};",
            str_field(field, "name"),
            optional,
            arkts_contract_type(str_field(field, "type"), spec)
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_arkts_model_index(spec: &Value) -> String {
    let mut lines = vec!["// GENERATED. Do not edit by hand.".to_string()];
    for entry in contract_model_entries(spec) {
        lines.push(format!(
            "export * from './{}{}';",
            if entry.suffix.is_empty() {
                String::new()
            } else {
                format!("{}/", entry.suffix.replace('.', "/"))
            },
            model_file_stem(&entry.name, true)
        ));
    }
    lines.join("\n")
}

fn emit_arkts_listener_common() -> String {
    [
        "// GENERATED. Do not edit by hand.",
        "/** Callback invoked for one typed SDK notification. */",
        "export type EventCallback<T> = (event: T) => void;",
        "",
        "/** Disposable local listener registration returned by high-level `on*` APIs. */",
        "export interface EventSubscription {",
        "  readonly id: string;",
        "  unsubscribe(): void;",
        "}",
    ]
    .join("\n")
}

fn emit_arkts_listener_group(kind: &str, listeners: &[&Value]) -> String {
    let payloads = listeners
        .iter()
        .map(|listener| str_field(listener, "payload").to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(", ");
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        format!("import {{ {payloads} }} from '../model';"),
        String::new(),
        format!("/** {} listener callbacks. */", pascal_case(kind)),
        format!("export interface {} {{", listener_interface_name(kind)),
    ];
    for listener in listeners {
        lines.push(format!("  /** {} */", str_field(listener, "description")));
        lines.push(format!(
            "  {}?(event: {}): void;",
            str_field(listener, "name"),
            str_field(listener, "payload")
        ));
    }
    if kind == "message" {
        lines.extend([
            "}".to_string(),
            String::new(),
            "/** Direct callback for `messages.sendMessage(request, callback)` progress and terminal states. */".to_string(),
            "export interface MessageSendCallback {".to_string(),
            "  /** Message upload or send progress changed. */".to_string(),
            "  onProgress?(event: ProgressEvent): void;".to_string(),
            "  /** Message send completed successfully. */".to_string(),
            "  onSuccess?(event: MessageSendAckEvent): void;".to_string(),
            "  /** Message send failed. */".to_string(),
            "  onFailure?(event: MessageSendFailedEvent): void;".to_string(),
        ]);
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_arkts_listener_index(spec: &Value) -> String {
    let groups = typescript_listener_groups(spec);
    let mut lines = vec!["// GENERATED. Do not edit by hand.".to_string()];
    lines.push("export * from './common';".to_string());
    for kind in groups.keys() {
        lines.push(format!("export * from './{kind}';"));
    }
    lines.push(String::new());
    for kind in groups.keys() {
        lines.push(format!(
            "import {{ {} }} from './{kind}';",
            listener_interface_name(kind)
        ));
    }
    lines.extend([
        String::new(),
        "/** Optional callback surface for apps that prefer one listener object. */".to_string(),
        format!(
            "export interface FlareImEventListener extends {} {{}}",
            groups
                .keys()
                .map(|kind| listener_interface_name(kind))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ]);
    lines.join("\n")
}
