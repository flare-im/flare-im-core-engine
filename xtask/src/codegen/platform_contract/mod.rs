use anyhow::{Result, bail};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::naming::cangjie_field_name;
use crate::{
    GeneratedTextTarget, all_spec_enums, all_spec_models, arr, child_arr, core_root,
    is_known_ts_model_type, is_list_type_name, json_quote, kotlin_model_package_imports,
    list_inner_type_name, listener_interface_name, listener_payloads, load_expanded_client_spec,
    load_json, lower_first, model_package_suffix, pascal_case, remove_output_paths,
    screaming_snake, single_trailing_newline, snake_case, spec_enum_names, spec_model_names,
    str_field, swift_identifier, typescript_listener_groups, upsert_text_file,
};

mod bridge;
use bridge::native_bridge_contract_targets;
mod dart;
use dart::dart_contract_targets;
mod kotlin;
use kotlin::kotlin_contract_targets;
mod swift;
use swift::swift_contract_targets;
mod arkts;
use arkts::arkts_contract_targets;
mod cangjie;
use cangjie::cangjie_contract_targets;

pub(crate) fn emit_platform_contract_files(root: &Path, check: bool) -> Result<()> {
    let spec = load_expanded_client_spec(root)?;
    let event_codes = load_event_codes(root)?;
    let mut drifted = Vec::new();
    if !check {
        clean_platform_contract_outputs(root)?;
    }
    for target in platform_contract_targets(root, &spec, &event_codes) {
        let body = single_trailing_newline(&target.body);
        upsert_text_file(
            &target.path,
            &super::with_generated_header(&target.path, &body),
            check,
            &mut drifted,
        )?;
    }
    if !drifted.is_empty() {
        let details = drifted.join("\n  - ");
        bail!("Rust-owned platform contract output drifted:\n  - {details}");
    }
    if !check {
        println!("Rust-owned platform model/listener/callback artifacts generated");
    }
    Ok(())
}

fn clean_platform_contract_outputs(root: &Path) -> Result<()> {
    remove_output_paths([
        root.join("packages/flare-core-flutter-sdk/lib/src/generated/model"),
        root.join("packages/flare-core-flutter-sdk/lib/src/generated/listener"),
        root.join("packages/flare-core-flutter-sdk/lib/src/generated/callback"),
        root.join("packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/model"),
        root.join("packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/listener"),
        root.join("packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/callback"),
        root.join("packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/generated/Model"),
        root.join("packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/generated/Listener"),
        root.join("packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/generated/Callback"),
        root.join("packages/flare-core-harmony-arkts-sdk/src/main/ets/generated/model"),
        root.join("packages/flare-core-harmony-arkts-sdk/src/main/ets/generated/listener"),
        root.join("packages/flare-core-harmony-cangjie-sdk/src/generated/model"),
        root.join("packages/flare-core-harmony-cangjie-sdk/src/generated/listener"),
        // Retired: each platform's hand-written PlatformLifecycle replaces the generated bridge.
        root.join("packages/flare-core-flutter-sdk/lib/src/lifecycle/heartbeat_lifecycle_bridge.dart"),
        root.join(
            "packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/lifecycle/HeartbeatLifecycleBridge.kt",
        ),
        root.join(
            "packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/Lifecycle/HeartbeatLifecycleBridge.swift",
        ),
        root.join(
            "packages/flare-core-harmony-arkts-sdk/src/main/ets/lifecycle/HeartbeatLifecycleBridge.ets",
        ),
        root.join("packages/flare-core-harmony-cangjie-sdk/src/lifecycle/HeartbeatLifecycleBridge.cj"),
    ])
}

fn platform_contract_targets(
    root: &Path,
    spec: &Value,
    event_codes: &[EventCodeEntry],
) -> Vec<GeneratedTextTarget> {
    let mut targets = Vec::new();
    targets.extend(native_bridge_contract_targets(root, spec));
    targets.extend(dart_contract_targets(root, spec, event_codes));
    targets.extend(kotlin_contract_targets(root, spec, event_codes));
    targets.extend(swift_contract_targets(root, spec, event_codes));
    targets.extend(arkts_contract_targets(root, spec));
    targets.extend(cangjie_contract_targets(root, spec));
    targets
}

#[derive(Clone, Debug)]
struct EventCodeEntry {
    id: String,
    code: i64,
    c_code_name: String,
}

fn load_event_codes(root: &Path) -> Result<Vec<EventCodeEntry>> {
    let path = core_root(root).join("bindings/contract/events.json");
    let json = load_json(&path)?;
    let mut entries = arr(json.get("events").unwrap_or(&Value::Null))
        .iter()
        .filter_map(|event| {
            let id = str_field(event, "id");
            let c_code_name = str_field(event, "cCodeName");
            let code = event.get("cCode")?.as_i64()?;
            Some(EventCodeEntry {
                id: id.to_string(),
                code,
                c_code_name: c_code_name.to_string(),
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| a.code.cmp(&b.code).then_with(|| a.id.cmp(&b.id)));
    Ok(entries)
}

fn event_code_camel_name(id: &str) -> String {
    lower_first(&pascal_case(&id.replace('.', "_")))
}

fn event_code_const_name(entry: &EventCodeEntry) -> String {
    entry
        .c_code_name
        .strip_prefix("FLARE_EVENT_")
        .unwrap_or(&entry.c_code_name)
        .to_string()
}

#[derive(Clone, Debug)]
struct ContractModelEntry {
    name: String,
    suffix: String,
}

fn contract_model_entries(spec: &Value) -> Vec<ContractModelEntry> {
    let mut entries = Vec::new();
    for group in child_arr(spec, "modelGroups") {
        for enum_value in child_arr(group, "enums") {
            let name = str_field(enum_value, "name").to_string();
            entries.push(ContractModelEntry {
                suffix: model_package_suffix(&name).to_string(),
                name,
            });
        }
        for model in child_arr(group, "models") {
            let name = str_field(model, "name").to_string();
            entries.push(ContractModelEntry {
                suffix: model_package_suffix(&name).to_string(),
                name,
            });
        }
    }
    entries
}

fn contract_type_suffixes(spec: &Value) -> BTreeMap<String, String> {
    contract_model_entries(spec)
        .into_iter()
        .map(|entry| (entry.name, entry.suffix))
        .collect()
}

fn contract_model_dependency_names(model: &Value, spec: &Value) -> BTreeSet<String> {
    let known = spec_model_names(spec)
        .into_iter()
        .chain(spec_enum_names(spec))
        .collect::<BTreeSet<_>>();
    child_arr(model, "fields")
        .iter()
        .filter_map(|field| {
            let type_name = str_field(field, "type");
            let inner = list_inner_type_name(type_name);
            if known.contains(inner) && inner != str_field(model, "name") {
                Some(inner.to_string())
            } else {
                None
            }
        })
        .collect()
}

fn contract_field_required(field: &Value) -> bool {
    field
        .get("required")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn suffix_path(suffix: &str) -> PathBuf {
    let mut path = PathBuf::new();
    for part in suffix.split('.').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    path
}

fn relative_contract_path(from_suffix: &str, to_suffix: &str, file: &str) -> String {
    if from_suffix == to_suffix {
        return file.to_string();
    }
    let mut parts = Vec::<String>::new();
    for _ in from_suffix.split('.').filter(|part| !part.is_empty()) {
        parts.push("..".to_string());
    }
    for part in to_suffix.split('.').filter(|part| !part.is_empty()) {
        parts.push(part.to_string());
    }
    parts.push(file.to_string());
    parts.join("/")
}

fn model_file_stem(name: &str, snake: bool) -> String {
    if snake {
        snake_case(name)
    } else {
        name.to_string()
    }
}

/// `(name, sensitive)` of each spec field, for [`super::redaction`].
fn redaction_fields(model: &Value) -> Vec<(&str, bool)> {
    child_arr(model, "fields")
        .iter()
        .map(|field| {
            let sensitive = field.get("sensitive").and_then(Value::as_bool) == Some(true);
            (str_field(field, "name"), sensitive)
        })
        .collect()
}
