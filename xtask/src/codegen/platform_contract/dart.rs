use super::*;

pub(super) fn dart_contract_targets(
    root: &Path,
    spec: &Value,
    event_codes: &[EventCodeEntry],
) -> Vec<GeneratedTextTarget> {
    let src_root = root.join("packages/flare-core-flutter-sdk/lib/src");
    let model_root = src_root.join("generated/model");
    let listener_root = src_root.join("generated/listener");
    let callback_root = src_root.join("generated/callback");
    let mut targets = Vec::new();
    for enum_value in all_spec_enums(spec) {
        let name = str_field(enum_value, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{}.dart", snake_case(name))),
            body: emit_dart_model_enum(enum_value),
        });
    }
    for model in all_spec_models(spec) {
        let name = str_field(model, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{}.dart", snake_case(name))),
            body: emit_dart_model_class(model, spec),
        });
    }
    targets.push(GeneratedTextTarget {
        path: model_root.join("catalog/message_build_catalog.dart"),
        body: emit_dart_message_build_catalog(spec),
    });
    targets.push(GeneratedTextTarget {
        path: model_root.join("event/event_code.dart"),
        body: emit_dart_event_code(event_codes),
    });
    targets.push(GeneratedTextTarget {
        path: model_root.join("model.dart"),
        body: emit_dart_model_index(spec, true),
    });
    targets.push(GeneratedTextTarget {
        path: listener_root.join("common.dart"),
        body: emit_dart_listener_common(),
    });
    for (kind, listeners) in typescript_listener_groups(spec) {
        targets.push(GeneratedTextTarget {
            path: listener_root.join(format!("{kind}.dart")),
            body: emit_dart_listener_group(&kind, &listeners),
        });
    }
    targets.push(GeneratedTextTarget {
        path: listener_root.join("listener.dart"),
        body: emit_dart_listener_index(spec),
    });
    targets.push(GeneratedTextTarget {
        path: callback_root.join("message_send_callback.dart"),
        body: emit_dart_message_send_callback(),
    });
    targets.push(GeneratedTextTarget {
        path: callback_root.join("callback.dart"),
        body: "// GENERATED. Do not edit by hand.\nexport 'message_send_callback.dart';"
            .to_string(),
    });
    targets
}

fn emit_dart_event_code(event_codes: &[EventCodeEntry]) -> String {
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "final class EventCode {".to_string(),
        "  const EventCode._();".to_string(),
    ];
    for entry in event_codes {
        lines.push(format!(
            "  static const int {} = {};",
            event_code_camel_name(&entry.id),
            entry.code
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn dart_contract_type(type_name: &str, spec: &Value) -> String {
    match type_name {
        "String" => "String".to_string(),
        "Boolean" => "bool".to_string(),
        "Int32" | "Int64" | "UInt32" | "UInt64" => "int".to_string(),
        "Float" | "Double" => "double".to_string(),
        "JsonObject" => "Map<String, Object?>".to_string(),
        "StringMap" => "Map<String, String>".to_string(),
        "BinaryMap" => "Map<String, List<int>>".to_string(),
        "StringList" => "List<String>".to_string(),
        _ if is_list_type_name(type_name) => {
            let inner = list_inner_type_name(type_name);
            format!("List<{}>", dart_contract_type(inner, spec))
        }
        _ if is_known_ts_model_type(type_name, spec) => type_name.to_string(),
        _ => "Map<String, Object?>".to_string(),
    }
}

fn dart_field_type(field: &Value, spec: &Value) -> String {
    let mut ty = dart_contract_type(str_field(field, "type"), spec);
    if !contract_field_required(field) {
        ty.push('?');
    }
    ty
}

fn dart_default_value(type_name: &str) -> Option<&'static str> {
    match type_name {
        "String" => Some("''"),
        "Boolean" => Some("false"),
        "Int32" | "Int64" | "UInt32" | "UInt64" => Some("0"),
        "Float" | "Double" => Some("0.0"),
        "JsonObject" | "StringMap" | "BinaryMap" => Some("const {}"),
        "StringList" => Some("const []"),
        _ if is_list_type_name(type_name) => Some("const []"),
        _ => None,
    }
}

fn dart_model_imports(model: &Value, spec: &Value) -> Vec<String> {
    let suffixes = contract_type_suffixes(spec);
    let current_suffix = model_package_suffix(str_field(model, "name"));
    contract_model_dependency_names(model, spec)
        .into_iter()
        .filter_map(|name| {
            let dep_suffix = suffixes.get(&name)?;
            let file = format!("{}.dart", snake_case(&name));
            let rel = relative_contract_path(current_suffix, dep_suffix, &file);
            Some(format!("import '{}';", rel))
        })
        .collect()
}

fn emit_dart_model_enum(enum_value: &Value) -> String {
    let values = child_arr(enum_value, "values")
        .iter()
        .filter_map(Value::as_str)
        .map(|value| lower_first(&pascal_case(value)))
        .collect::<Vec<_>>()
        .join(", ");
    [
        "// GENERATED. Do not edit by hand.".to_string(),
        format!("/// {}", str_field(enum_value, "description")),
        format!("enum {} {{ {values} }}", str_field(enum_value, "name")),
    ]
    .join("\n")
}

fn emit_dart_model_class(model: &Value, spec: &Value) -> String {
    if str_field(model, "name") == "ViewSnapshot" {
        return [
            "// GENERATED. Do not edit by hand.",
            "",
            "/// Tagged snapshot emitted by core observable views.",
            "final class ViewSnapshot {",
            "  /// wire: `viewType`. Snapshot tag: timeline or conversationList.",
            "  final String viewType;",
            "  /// wire: `data`. Snapshot payload selected by viewType.",
            "  final Object? data;",
            "",
            "  const ViewSnapshot({",
            "    this.viewType = '',",
            "    this.data,",
            "  });",
            "}",
        ]
        .join("\n");
    }

    let mut lines = vec!["// GENERATED. Do not edit by hand.".to_string()];
    lines.extend(dart_model_imports(model, spec));
    lines.extend([
        String::new(),
        format!("/// {}", str_field(model, "description")),
        format!("final class {} {{", str_field(model, "name")),
    ]);
    for field in child_arr(model, "fields") {
        lines.push(format!(
            "  /// wire: `{}`. {}",
            str_field(field, "wireName"),
            str_field(field, "description")
        ));
        lines.push(format!(
            "  final {} {};",
            dart_field_type(field, spec),
            str_field(field, "name")
        ));
    }
    // Dart 不接受空的命名参数列表。
    if child_arr(model, "fields").is_empty() {
        lines.extend([
            format!("  const {}();", str_field(model, "name")),
            "}".to_string(),
        ]);
        return lines.join("\n");
    }
    lines.extend([
        String::new(),
        format!("  const {}({{", str_field(model, "name")),
    ]);
    for field in child_arr(model, "fields") {
        let name = str_field(field, "name");
        let type_name = str_field(field, "type");
        if !contract_field_required(field) {
            lines.push(format!("    this.{name},"));
        } else if field["default"] == true {
            lines.push(format!("    this.{name} = true,"));
        } else if let Some(default_value) = dart_default_value(type_name) {
            lines.push(format!("    this.{name} = {default_value},"));
        } else {
            lines.push(format!("    required this.{name},"));
        }
    }
    lines.push("  });".to_string());
    if str_field(model, "name") == "Message" {
        lines.push("  Message withRetentionPolicy(String policy) => Message(".to_string());
        for field in child_arr(model, "fields") {
            let name = str_field(field, "name");
            let value = if name == "retentionPolicy" {
                "policy"
            } else {
                name
            };
            lines.push(format!("    {name}: {value},"));
        }
        lines.push("  );".to_string());
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_dart_message_build_catalog(spec: &Value) -> String {
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "import 'message_build_catalog_entry.dart';".to_string(),
        "import 'message_build_op.dart';".to_string(),
        "import '../common/enums/message_content_type.dart';".to_string(),
        String::new(),
        "/// All supported quick-build operations for MessageBuilderApi.".to_string(),
        "const List<MessageBuildCatalogEntry> messageBuildCatalog = [".to_string(),
    ];
    for entry in child_arr(
        spec.get("messageBuildCatalog").unwrap_or(&Value::Null),
        "entries",
    ) {
        lines.push(format!(
            "  MessageBuildCatalogEntry(op: MessageBuildOp.{}, method: {}, requestType: {}, contentType: MessageContentType.{}, messageType: {}, summary: {}, stability: {}),",
            lower_first(&pascal_case(str_field(entry, "op"))),
            json_quote(str_field(entry, "method")),
            json_quote(str_field(entry, "request")),
            lower_first(&pascal_case(str_field(entry, "contentType"))),
            entry.get("messageType").and_then(Value::as_i64).unwrap_or_default(),
            json_quote(str_field(entry, "summary")),
            json_quote(entry.get("stability").and_then(Value::as_str).unwrap_or("stable")),
        ));
    }
    lines.push("];".to_string());
    lines.join("\n")
}

fn emit_dart_model_index(spec: &Value, include_event_code: bool) -> String {
    let mut lines = vec!["// GENERATED. Do not edit by hand.".to_string()];
    for entry in contract_model_entries(spec) {
        lines.push(format!(
            "export '{}{}.dart';",
            if entry.suffix.is_empty() {
                String::new()
            } else {
                format!("{}/", entry.suffix.replace('.', "/"))
            },
            model_file_stem(&entry.name, true)
        ));
    }
    lines.push("export 'catalog/message_build_catalog.dart';".to_string());
    if include_event_code {
        lines.push("export 'event/event_code.dart';".to_string());
    }
    lines.join("\n")
}

fn emit_dart_listener_common() -> String {
    [
        "// GENERATED. Do not edit by hand.",
        "/// Callback invoked for one typed SDK notification.",
        "typedef EventCallback<T> = void Function(T event);",
        "",
        "/// Disposable local listener registration returned by high-level `on*` APIs.",
        "abstract interface class EventSubscription {",
        "  Object get id;",
        "  void unsubscribe();",
        "}",
    ]
    .join("\n")
}

fn emit_dart_listener_group(kind: &str, listeners: &[&Value]) -> String {
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "import '../model/model.dart';".to_string(),
        String::new(),
        format!("/// {} listener callbacks.", pascal_case(kind)),
        format!("abstract class {} {{", listener_interface_name(kind)),
        format!("  const {}();", listener_interface_name(kind)),
    ];
    append_dart_listener_callbacks(&mut lines, listeners, false);
    lines.push("}".to_string());
    lines.join("\n")
}

fn append_dart_listener_callbacks(lines: &mut Vec<String>, listeners: &[&Value], overrides: bool) {
    for listener in listeners {
        lines.push(format!("  /// {}", str_field(listener, "description")));
        if overrides {
            lines.push("  @override".to_string());
        }
        lines.push(format!(
            "  void {}({} event) {{}}",
            str_field(listener, "name"),
            str_field(listener, "payload")
        ));
    }
}

fn emit_dart_listener_index(spec: &Value) -> String {
    let groups = typescript_listener_groups(spec);
    let mut lines = vec!["// GENERATED. Do not edit by hand.".to_string()];
    lines.push("export 'common.dart';".to_string());
    for kind in groups.keys() {
        lines.push(format!("export '{kind}.dart';"));
    }
    lines.push(String::new());
    lines.push("import '../model/model.dart';".to_string());
    for kind in groups.keys() {
        lines.push(format!("import '{kind}.dart';"));
    }
    lines.extend([
        String::new(),
        "/// Optional callback surface for apps that prefer one listener object.".to_string(),
        format!(
            "abstract class FlareImEventListener\n    implements {} {{",
            groups
                .keys()
                .map(|kind| listener_interface_name(kind))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        "  const FlareImEventListener();".to_string(),
    ]);
    for listeners in groups.values() {
        append_dart_listener_callbacks(&mut lines, listeners, true);
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_dart_message_send_callback() -> String {
    [
        "// GENERATED. Do not edit by hand.",
        "import '../model/model.dart';",
        "",
        "/// Direct callback for `messages.sendMessage(request, callback)` progress and terminal states.",
        "abstract class MessageSendCallback {",
        "  const MessageSendCallback();",
        "  /// Message upload or send progress changed.",
        "  void onProgress(ProgressEvent event) {}",
        "  /// Message send completed successfully.",
        "  void onSuccess(MessageSendAckEvent event) {}",
        "  /// Message send failed.",
        "  void onFailure(MessageSendFailedEvent event) {}",
        "}",
    ]
    .join("\n")
}
