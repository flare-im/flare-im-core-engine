use super::*;

pub(super) fn swift_contract_targets(
    root: &Path,
    spec: &Value,
    event_codes: &[EventCodeEntry],
) -> Vec<GeneratedTextTarget> {
    let src_root = root.join("packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK");
    let model_root = src_root.join("generated/Model");
    let listener_root = src_root.join("generated/Listener");
    let callback_root = src_root.join("generated/Callback");
    let mut targets = Vec::new();
    for enum_value in all_spec_enums(spec) {
        let name = str_field(enum_value, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{name}.swift")),
            body: emit_swift_model_enum(enum_value),
        });
    }
    for model in all_spec_models(spec) {
        let name = str_field(model, "name");
        targets.push(GeneratedTextTarget {
            path: model_root
                .join(suffix_path(model_package_suffix(name)))
                .join(format!("{name}.swift")),
            body: emit_swift_model_struct(model, spec),
        });
    }
    targets.push(GeneratedTextTarget {
        path: model_root.join("event/EventCode.swift"),
        body: emit_swift_event_code(event_codes),
    });
    for (kind, listeners) in typescript_listener_groups(spec) {
        targets.push(GeneratedTextTarget {
            path: listener_root.join(format!("{}Listener.swift", pascal_case(&kind))),
            body: emit_swift_listener_group(&kind, &listeners),
        });
    }
    targets.push(GeneratedTextTarget {
        path: listener_root.join("Common.swift"),
        body: emit_swift_listener_common(),
    });
    targets.push(GeneratedTextTarget {
        path: listener_root.join("FlareImEventListener.swift"),
        body: emit_swift_listener_index(spec),
    });
    targets.push(GeneratedTextTarget {
        path: callback_root.join("MessageSendCallback.swift"),
        body: emit_swift_message_send_callback(),
    });
    targets
}

fn emit_swift_event_code(event_codes: &[EventCodeEntry]) -> String {
    let mut lines = vec![
        "import Foundation".to_string(),
        String::new(),
        "/// GENERATED. Do not edit by hand.".to_string(),
        "public enum EventCode {".to_string(),
    ];
    for entry in event_codes {
        lines.push(format!(
            "    public static let {}: Int = {}",
            event_code_camel_name(&entry.id),
            entry.code
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn swift_contract_type(type_name: &str, spec: &Value) -> String {
    match type_name {
        "String" => "String".to_string(),
        "Boolean" => "Bool".to_string(),
        "Int32" => "Int32".to_string(),
        "Int64" => "Int64".to_string(),
        "UInt32" => "UInt32".to_string(),
        "UInt64" => "UInt64".to_string(),
        "Float" | "Double" => "Double".to_string(),
        "JsonObject" => "[String: AnySendable]".to_string(),
        "StringMap" => "[String: String]".to_string(),
        "BinaryMap" => "[String: [UInt8]]".to_string(),
        "StringList" => "[String]".to_string(),
        _ if is_list_type_name(type_name) => {
            let inner = list_inner_type_name(type_name);
            format!("[{}]", swift_contract_type(inner, spec))
        }
        _ if is_known_ts_model_type(type_name, spec) => type_name.to_string(),
        _ => "[String: String]".to_string(),
    }
}

fn swift_model_field_type(model_name: &str, field: &Value, spec: &Value) -> String {
    let mut ty = if model_name == "ViewSnapshot" && str_field(field, "name") == "data" {
        "[String: AnySendable]".to_string()
    } else {
        swift_contract_type(str_field(field, "type"), spec)
    };
    if !contract_field_required(field) {
        ty.push('?');
    }
    ty
}

fn swift_type_contains_json_object(
    type_name: &str,
    spec: &Value,
    visiting: &mut BTreeSet<String>,
) -> bool {
    match type_name {
        "JsonObject" => true,
        _ if is_list_type_name(type_name) => {
            swift_type_contains_json_object(list_inner_type_name(type_name), spec, visiting)
        }
        _ if is_known_ts_model_type(type_name, spec) => {
            swift_model_contains_json_object(type_name, spec, visiting)
        }
        _ => false,
    }
}

fn swift_model_contains_json_object(
    model_name: &str,
    spec: &Value,
    visiting: &mut BTreeSet<String>,
) -> bool {
    if !visiting.insert(model_name.to_string()) {
        return false;
    }
    let Some(model) = all_spec_models(spec)
        .into_iter()
        .find(|model| str_field(model, "name") == model_name)
    else {
        return false;
    };
    child_arr(model, "fields")
        .iter()
        .any(|field| swift_type_contains_json_object(str_field(field, "type"), spec, visiting))
}

fn swift_default_value(type_name: &str) -> Option<&'static str> {
    match type_name {
        "String" => Some("\"\""),
        "Boolean" => Some("false"),
        "Int32" | "Int64" | "UInt32" | "UInt64" => Some("0"),
        "Float" | "Double" => Some("0.0"),
        "JsonObject" | "StringMap" | "BinaryMap" => Some("[:]"),
        "StringList" => Some("[]"),
        _ if is_list_type_name(type_name) => Some("[]"),
        _ => None,
    }
}

fn emit_swift_model_enum(enum_value: &Value) -> String {
    let name = str_field(enum_value, "name");
    let mut lines = vec![
        "import Foundation".to_string(),
        String::new(),
        "/// GENERATED. Do not edit by hand.".to_string(),
        format!("/// {}", str_field(enum_value, "description")),
        format!("public enum {name}: String, Codable, Sendable {{"),
    ];
    for value in child_arr(enum_value, "values")
        .iter()
        .filter_map(Value::as_str)
    {
        lines.push(format!(
            "    case {} = {}",
            swift_identifier(&lower_first(&pascal_case(value))),
            json_quote(value)
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_swift_model_struct(model: &Value, spec: &Value) -> String {
    let name = str_field(model, "name");
    let conformances = if swift_model_contains_json_object(name, spec, &mut BTreeSet::new()) {
        "Sendable"
    } else {
        "Codable, Sendable"
    };
    let mut lines = vec![
        "import Foundation".to_string(),
        String::new(),
        "/// GENERATED. Do not edit by hand.".to_string(),
        format!("/// {}", str_field(model, "description")),
        format!("public struct {name}: {conformances} {{"),
    ];
    for field in child_arr(model, "fields") {
        lines.push(format!(
            "    /// wire: `{}`. {}",
            str_field(field, "wireName"),
            str_field(field, "description")
        ));
        lines.push(format!(
            "    public let {}: {}",
            swift_identifier(str_field(field, "name")),
            swift_model_field_type(name, field, spec)
        ));
    }
    lines.push(String::new());
    let params = child_arr(model, "fields")
        .iter()
        .map(|field| {
            let default = if !contract_field_required(field) {
                " = nil".to_string()
            } else if field["default"] == true {
                " = true".to_string()
            } else {
                swift_default_value(str_field(field, "type"))
                    .map(|value| format!(" = {value}"))
                    .unwrap_or_default()
            };
            format!(
                "{}: {}{}",
                swift_identifier(str_field(field, "name")),
                swift_model_field_type(name, field, spec),
                default
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    lines.push(format!("    public init({params}) {{"));
    for field in child_arr(model, "fields") {
        let name = swift_identifier(str_field(field, "name"));
        lines.push(format!("        self.{name} = {name}"));
    }
    lines.push("    }".to_string());
    lines.push("}".to_string());
    if let Some(ext) = crate::codegen::redaction::swift_extension(name, &redaction_fields(model)) {
        lines.push(String::new());
        lines.extend(ext);
    }
    lines.join("\n")
}

fn emit_swift_listener_common() -> String {
    [
        "import Foundation",
        "",
        "/// GENERATED. Do not edit by hand.",
        "public typealias EventCallback<T> = @Sendable (T) -> Void",
        "",
        "public protocol EventSubscription: AnyObject {",
        "    var id: String { get }",
        "    func unsubscribe()",
        "}",
    ]
    .join("\n")
}

fn emit_swift_listener_group(kind: &str, listeners: &[&Value]) -> String {
    let iface = listener_interface_name(kind);
    let mut lines = vec![
        "import Foundation".to_string(),
        String::new(),
        "/// GENERATED. Do not edit by hand.".to_string(),
        format!("/// {} listener callbacks.", pascal_case(kind)),
        format!("public protocol {iface}: AnyObject {{"),
    ];
    for listener in listeners {
        lines.push(format!("    /// {}", str_field(listener, "description")));
        lines.push(format!(
            "    func {}(_ event: {})",
            str_field(listener, "name"),
            str_field(listener, "payload")
        ));
    }
    lines.extend([
        "}".to_string(),
        String::new(),
        format!("public extension {iface} {{"),
    ]);
    for listener in listeners {
        lines.push(format!(
            "    func {}(_ event: {}) {{}}",
            str_field(listener, "name"),
            str_field(listener, "payload")
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_swift_listener_index(spec: &Value) -> String {
    let groups = typescript_listener_groups(spec);
    [
        "import Foundation".to_string(),
        String::new(),
        "/// GENERATED. Do not edit by hand.".to_string(),
        "/// Optional callback surface for apps that prefer one listener object.".to_string(),
        format!(
            "public protocol FlareImEventListener: AnyObject, {} {{}}",
            groups
                .keys()
                .map(|kind| listener_interface_name(kind))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ]
    .join("\n")
}

fn emit_swift_message_send_callback() -> String {
    [
        "import Foundation",
        "",
        "/// GENERATED. Do not edit by hand.",
        "/// Direct callback for `messages.sendMessage(request, callback)` progress and terminal states.",
        "public protocol MessageSendCallback: AnyObject {",
        "    /// Message upload or send progress changed.",
        "    func onProgress(_ event: ProgressEvent)",
        "    /// Message send completed successfully.",
        "    func onSuccess(_ event: MessageSendAckEvent)",
        "    /// Message send failed.",
        "    func onFailure(_ event: MessageSendFailedEvent)",
        "}",
        "",
        "public extension MessageSendCallback {",
        "    func onProgress(_ event: ProgressEvent) {}",
        "    func onSuccess(_ event: MessageSendAckEvent) {}",
        "    func onFailure(_ event: MessageSendFailedEvent) {}",
        "}",
    ]
    .join("\n")
}
