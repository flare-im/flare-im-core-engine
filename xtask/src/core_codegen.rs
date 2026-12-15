use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use flare_im_core_engine::client::SdkConfigOverlay;
use flare_im_core_engine::model::conversation::ConversationType as SdkConversationType;
use flare_im_core_engine::model::message::{MessageLocalState, ReactionEntry};
use flare_im_core_engine::model::{
    BootstrapHomeTimelineRequest, ConversationListQuery, ConversationParticipantView,
    ConversationTimelineSnapshot, ConversationVersion, ConversationView, Elem,
    HomeTimelineSnapshot, IMMessage, MediaAccessUrl, MediaResolvedAccess, MessagePreviewElem,
    MessageSearchKind, MessageSearchQuery, OpenConversationTimelineRequest, StartupHomeSyncRequest,
    StartupHomeSyncResponse, SyncConversationSummariesRequest, SyncConversationSummariesResponse,
    TimelineFreshness, TimelineSyncState, UploadedMedia, ViewOpenResponse,
};
use flare_im_core_engine::schemars::schema_for;
use flare_im_core_engine::serde::Deserialize;
use flare_im_core_engine::serde_json::{self, Value};
use flare_im_core_protocol::common::ConversationType as ProtoConversationType;

mod abi;
mod bindings;
mod contracts;
mod dispatch;
mod schema;

use abi::*;
use dispatch::*;
use schema::*;

pub(crate) fn run(command: &str) -> Result<()> {
    let root = workspace_root()?;
    ensure_no_python_contract_tools(&root)?;
    let contracts = Contracts::load(&root)?;
    let client_config = ClientConfigContract::load(&root)?;

    match command {
        "verify" => {
            contracts.verify()?;
            client_config.verify()?;
            SchemaCatalog::new().verify()?;
            ensure_conversation_type_proto_parity()?;
            println!("contract verify passed");
        }
        "schema" => {
            SchemaCatalog::new().write(&root, false)?;
        }
        "schema-check" => {
            SchemaCatalog::new().write(&root, true)?;
        }
        "codegen" => {
            contracts.verify()?;
            client_config.verify()?;
            ensure_conversation_type_proto_parity()?;
            SchemaCatalog::new().write(&root, false)?;
            contracts.write_contract_outputs(&root, false)?;
            contracts.write_dispatch_outputs(&root, false)?;
            contracts.write_platform_outputs(&root, false)?;
            contracts.write_direct_invoke_outputs(&root, false)?;
            contracts.write_c_typed_abi_outputs(&root, false)?;
            contracts.write_event_outputs(&root, false)?;
            client_config.write(&root, false)?;
        }
        "check" => {
            contracts.verify()?;
            client_config.verify()?;
            ensure_conversation_type_proto_parity()?;
            SchemaCatalog::new().write(&root, true)?;
            contracts.write_contract_outputs(&root, true)?;
            contracts.write_dispatch_outputs(&root, true)?;
            contracts.write_platform_outputs(&root, true)?;
            contracts.write_direct_invoke_outputs(&root, true)?;
            contracts.write_c_typed_abi_outputs(&root, true)?;
            contracts.write_event_outputs(&root, true)?;
            client_config.write(&root, true)?;
        }
        "help" | "-h" | "--help" => print_help(),
        other => {
            print_help();
            bail!("unknown xtask command: {other}");
        }
    }

    Ok(())
}

fn print_help() {
    eprintln!("Usage: cargo xtask <schema|schema-check|core-codegen|core-codegen-check>");
    eprintln!(
        "  verify        Validate binding contract source files and generated model schema rules"
    );
    eprintln!("  schema        Generate Rust DTO JSON Schema artifacts");
    eprintln!("  schema-check  Verify generated Rust DTO JSON Schema artifacts are fresh");
    eprintln!("  codegen       Verify and generate binding artifacts");
    eprintln!("  check         Verify and assert generated binding artifacts are fresh");
}

fn ensure_no_python_contract_tools(root: &Path) -> Result<()> {
    let tools = root.join("bindings/contract/tools");
    let mut offenders = Vec::new();
    if tools.exists() {
        collect_python_contract_tool_offenders(&tools, &mut offenders)?;
    }

    if !offenders.is_empty() {
        bail!(
            "Python contract generators are retired; keep Rust codegen as the single generator: {}",
            offenders.join(", ")
        );
    }

    Ok(())
}

fn ensure_conversation_type_proto_parity() -> Result<()> {
    let expected = [
        (
            SdkConversationType::Unspecified,
            ProtoConversationType::Unspecified,
        ),
        (SdkConversationType::Single, ProtoConversationType::Single),
        (SdkConversationType::Group, ProtoConversationType::Group),
        (SdkConversationType::Ai, ProtoConversationType::Ai),
        (SdkConversationType::System, ProtoConversationType::System),
        (
            SdkConversationType::Customer,
            ProtoConversationType::Customer,
        ),
        (SdkConversationType::Temp, ProtoConversationType::Temp),
        (SdkConversationType::Channel, ProtoConversationType::Channel),
        (
            SdkConversationType::Broadcast,
            ProtoConversationType::Broadcast,
        ),
    ];

    let sdk_order = SdkConversationType::wire_order();
    let expected_order = expected.iter().map(|(sdk, _)| *sdk).collect::<Vec<_>>();
    if sdk_order != expected_order.as_slice() {
        bail!("SDK ConversationType wire order does not match proto parity contract");
    }

    for (sdk, proto) in expected {
        let sdk_wire_value = sdk.to_proto_int();
        let proto_wire_value = proto as i32;
        if sdk_wire_value != proto_wire_value {
            bail!(
                "ConversationType parity mismatch for {:?}: sdk={} proto={}",
                sdk,
                sdk_wire_value,
                proto_wire_value
            );
        }
    }
    Ok(())
}

fn collect_python_contract_tool_offenders(path: &Path, offenders: &mut Vec<String>) -> Result<()> {
    for entry in
        std::fs::read_dir(path).with_context(|| format!("failed to read {}", path.display()))?
    {
        let entry =
            entry.with_context(|| format!("failed to read entry under {}", path.display()))?;
        let child = entry.path();
        if child.file_name().is_some_and(|name| name == "__pycache__")
            || child
                .extension()
                .is_some_and(|extension| matches!(extension.to_str(), Some("py" | "pyc" | "pyo")))
        {
            offenders.push(child.display().to_string());
            continue;
        }
        if entry
            .file_type()
            .with_context(|| format!("failed to read file type for {}", child.display()))?
            .is_dir()
        {
            collect_python_contract_tool_offenders(&child, offenders)?;
        }
    }
    Ok(())
}

fn workspace_root() -> Result<PathBuf> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map(Path::to_path_buf)
        .context("xtask crate must live under the flare-im-core-engine workspace")
}

struct GeneratedOutput {
    path: PathBuf,
    content: String,
}

#[derive(Debug)]
struct CDispatchChannel {
    symbol: String,
    channel: String,
    runtime_group: String,
}

#[derive(Debug)]
struct ApiOperationRow {
    id: String,
    module: String,
    core: Option<String>,
    c_symbol: Option<String>,
    c_dispatch_op: Option<String>,
    tauri: Option<String>,
    dev_only: bool,
}

#[derive(Debug)]
struct MessageBuildOpRow {
    op: String,
    method: String,
    source_operation: String,
}

#[derive(Debug)]
struct ClientConfigContract {
    doc: Value,
}

impl ClientConfigContract {
    fn load(root: &Path) -> Result<Self> {
        let path = root.join("bindings/contract/client_config.json");
        let data = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let doc = serde_json::from_str(&data)
            .with_context(|| format!("failed to parse {}", path.display()))?;
        Ok(Self { doc })
    }

    fn verify(&self) -> Result<()> {
        self.init_request_example()?;
        self.sdk_config_example()?;
        ensure_client_config_keys_are_camel_case(&self.doc)?;
        ensure_client_config_has_no_removed_aliases(&self.doc)
    }

    fn write(&self, root: &Path, check: bool) -> Result<()> {
        write_generated_outputs(self.outputs(root)?, check, "cargo xtask codegen")
    }

    fn outputs(&self, root: &Path) -> Result<Vec<GeneratedOutput>> {
        Ok(vec![
            GeneratedOutput {
                path: root.join("bindings/shared/src/generated/client_config.rs"),
                content: self.render_runtime()?,
            },
            GeneratedOutput {
                path: root.join("bindings/wasm/src/generated/client_config.rs"),
                content: self.render_wasm(),
            },
            GeneratedOutput {
                path: root.join("bindings/uniffi/src/generated/client_config.rs"),
                content: self.render_uniffi(),
            },
            GeneratedOutput {
                path: root.join("bindings/c/src/generated/client_config.rs"),
                content: self.render_c()?,
            },
        ])
    }

    fn init_request_example(&self) -> Result<&Value> {
        self.doc
            .pointer("/initRequest/example")
            .filter(|value| value.is_object())
            .context("client_config.json must define object initRequest.example")
    }

    fn sdk_config_example(&self) -> Result<&Value> {
        self.doc
            .pointer("/initRequest/example/sdkConfig")
            .filter(|value| value.is_object())
            .context("client_config.json must define object initRequest.example.sdkConfig")
    }

    fn render_runtime(&self) -> Result<String> {
        let schema = serde_json::to_string(&self.doc)
            .context("failed to serialize client config contract JSON")?;
        let example = serde_json::to_string_pretty(self.init_request_example()?)
            .context("failed to serialize client init example JSON")?;
        Ok(format!(
            "{header}\n\
             /// Full client config contract document (JSON).\n\
             pub const CLIENT_CONFIG_CONTRACT_JSON: &str = {schema};\n\n\
             /// Example `client.init` / `sdk.init` request body.\n\
             pub const CLIENT_INIT_REQUEST_EXAMPLE_JSON: &str = {example};\n",
            header = client_config_header(),
            schema = rust_raw_string_literal(&schema),
            example = rust_raw_string_literal(&example),
        ))
    }

    fn render_wasm(&self) -> String {
        format!(
            "{}\n{}",
            client_config_header(),
            concat!(
                "use wasm_bindgen::prelude::*;\n\n",
                "/// Example init JSON for Web hosts (same shape as C/Tauri `sdkConfig`).\n",
                "#[wasm_bindgen(js_name = flareClientInitExampleJson)]\n",
                "pub fn flare_client_init_example_json() -> String {\n",
                "    flare_im_core_engine_bindings_runtime::CLIENT_INIT_REQUEST_EXAMPLE_JSON.to_string()\n",
                "}\n\n",
                "/// Full client config contract (access, app, timeouts, TLS).\n",
                "#[wasm_bindgen(js_name = flareClientConfigContractJson)]\n",
                "pub fn flare_client_config_contract_json() -> String {\n",
                "    flare_im_core_engine_bindings_runtime::CLIENT_CONFIG_CONTRACT_JSON.to_string()\n",
                "}\n",
            ),
        )
    }

    fn render_uniffi(&self) -> String {
        format!(
            "{}\n{}",
            client_config_header(),
            concat!(
                "/// Init/config contract JSON for mobile FFI planners.\n",
                "pub fn client_config_contract_json() -> String {\n",
                "    flare_im_core_engine_bindings_runtime::CLIENT_CONFIG_CONTRACT_JSON.to_string()\n",
                "}\n\n",
                "pub fn client_init_request_example_json() -> String {\n",
                "    flare_im_core_engine_bindings_runtime::CLIENT_INIT_REQUEST_EXAMPLE_JSON.to_string()\n",
                "}\n",
            ),
        )
    }

    fn render_c(&self) -> Result<String> {
        let example = serde_json::to_string_pretty(self.sdk_config_example()?)
            .context("failed to serialize C SDK config example JSON")?;
        Ok(format!(
            "{header}\n\
             //! C `flare_sdk_init` accepts UTF-8 JSON matching [flare_im_core_engine::client::SdkConfigOverlay].\n\
             //! Optional wrapper: `{{ \"environment\": \"...\", \"sdkConfig\": {{ ... }} }}` via `flare_sdk_invoke_json(\"client.init\", ...)`.\n\n\
             /// Example SdkConfigOverlay JSON (self-hosted Core endpoints + app info).\n\
             pub const FLARE_SDK_CONFIG_EXAMPLE_JSON: &str = {example};\n",
            header = client_config_header(),
            example = rust_raw_string_literal(&example),
        ))
    }
}

fn client_config_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/client_config.json\n"
}

fn contract_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/*.json\n"
}

fn c_events_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/events.json\n"
}

fn c_errors_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/errors.json\n"
}

fn write_generated_outputs(
    outputs: Vec<GeneratedOutput>,
    check: bool,
    command: &str,
) -> Result<()> {
    for output in outputs {
        if check {
            let current = std::fs::read_to_string(&output.path)
                .with_context(|| format!("generated output missing: {}", output.path.display()))?;
            if current != output.content {
                bail!(
                    "generated output is stale: {}; run `{command}`",
                    output.path.display()
                );
            }
        } else {
            if let Some(parent) = output.path.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            std::fs::write(&output.path, output.content)
                .with_context(|| format!("failed to write {}", output.path.display()))?;
        }
    }
    Ok(())
}

fn rust_raw_string_literal(content: &str) -> String {
    for hashes in 1..=8 {
        let hashes = "#".repeat(hashes);
        if !content.contains(&format!("\"{hashes}")) {
            return format!("r{hashes}\"{content}\"{hashes}");
        }
    }
    panic!("generated JSON contains unsupported raw string delimiter");
}

fn rust_string_literal(content: &str) -> String {
    serde_json::to_string(content).expect("string literal serialization cannot fail")
}

fn rust_option_string(value: Option<&str>) -> String {
    value
        .map(|value| format!("Some({})", rust_string_literal(value)))
        .unwrap_or_else(|| "None".to_string())
}

fn rustfmt_generated_rust(content: &str) -> Result<String> {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "flare-im-core-sdk-xtask-{}-{unique}.rs",
        std::process::id()
    ));

    std::fs::write(&path, content)
        .with_context(|| format!("failed to write rustfmt temp file {}", path.display()))?;
    let output = Command::new("rustfmt")
        .arg("--edition")
        .arg("2024")
        .arg("--config")
        .arg("skip_children=true")
        .arg(&path)
        .output()
        .with_context(|| format!("failed to spawn rustfmt for {}", path.display()))?;

    if !output.status.success() {
        let _ = std::fs::remove_file(&path);
        bail!(
            "rustfmt failed for generated Rust output: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    let formatted = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read rustfmt temp file {}", path.display()))?;
    let _ = std::fs::remove_file(&path);
    Ok(formatted)
}

fn direct_invoke_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/direct_invoke.json\n"
}

fn platform_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/apis.json\n"
}

fn c_typed_abi_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/c_typed_abi.json\n"
}

fn dispatch_header() -> &'static str {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/dispatch.json\n"
}

fn owned_clone_expr(value_expr: &str) -> String {
    value_expr.strip_prefix('&').map_or_else(
        || format!("{value_expr}.clone()"),
        |inner| format!("{inner}.clone()"),
    )
}

fn wire_key(name: &str) -> String {
    if name.starts_with('@') {
        return name.to_string();
    }
    let mut parts = name.split('_');
    let Some(first) = parts.next() else {
        return String::new();
    };
    let mut out = first.to_string();
    for part in parts {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    out
}

fn render_generated_mod(modules: &[&str]) -> String {
    let mut lines = modules
        .iter()
        .map(|module| format!("pub mod {module};"))
        .collect::<Vec<_>>();
    lines.push(String::new());
    lines.join("\n")
}

fn render_shared_generated_mod() -> String {
    [
        "pub mod client_config;\n",
        "pub mod contract;\n",
        "pub mod direct_invoke;\n",
        "pub mod dispatch;\n",
        "pub mod event_codes;\n",
        "pub mod event_registry;\n",
        "\n",
        "pub use client_config::{CLIENT_CONFIG_CONTRACT_JSON, CLIENT_INIT_REQUEST_EXAMPLE_JSON};\n",
        "pub use dispatch::{\n",
        "    CAPABILITY_DISPATCH_OPERATIONS, CONVERSATION_DISPATCH_OPERATIONS,\n",
        "    MEDIA_DISPATCH_OPERATIONS, MESSAGE_BUILD_OPERATIONS, MESSAGE_DISPATCH_OPERATIONS,\n",
        "};\n",
    ]
    .concat()
}

fn c_api_first_parts(value: Option<&Value>) -> (Option<String>, Option<String>) {
    c_api_entries(value)
        .into_iter()
        .next()
        .map_or((None, None), |(symbol, dispatch)| (Some(symbol), dispatch))
}

fn build_op_from_api_id(api_id: &str) -> Option<String> {
    let op = api_id.strip_prefix("message_builder.")?;
    op.starts_with("create_").then(|| op.to_string())
}

fn method_name_for_build_op(op: &str) -> String {
    format!(
        "build{}",
        pascal_case(op.strip_prefix("create_").unwrap_or(op), '_')
    )
}

fn message_build_ops(api_operations: &[ApiOperationRow]) -> Vec<MessageBuildOpRow> {
    let mut rows = BTreeMap::<String, MessageBuildOpRow>::new();
    for operation in api_operations {
        let Some(op) = build_op_from_api_id(&operation.id) else {
            continue;
        };
        rows.entry(op.clone()).or_insert_with(|| MessageBuildOpRow {
            method: method_name_for_build_op(&op),
            op,
            source_operation: operation.id.clone(),
        });
    }
    rows.into_values().collect()
}

fn uniffi_error_variant(name: &str) -> String {
    let stem = name
        .strip_prefix("FLARE_")
        .unwrap_or(name)
        .strip_prefix("ERR_")
        .unwrap_or_else(|| name.strip_prefix("FLARE_").unwrap_or(name));
    if stem == "OK" {
        return "Ok".to_string();
    }
    pascal_case(&stem.to_ascii_lowercase(), '_')
}

fn uniffi_event_variant(event_id: &str) -> String {
    pascal_case(&event_id.replace('.', "_"), '_')
}

fn pascal_case(value: &str, delimiter: char) -> String {
    value
        .split(delimiter)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            let Some(first) = chars.next() else {
                return String::new();
            };
            let mut out = String::new();
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
            out
        })
        .collect::<String>()
}

#[derive(Debug)]
struct Contracts {
    manifest: Manifest,
    apis: Apis,
    events: Events,
    errors: Errors,
    dispatch: Dispatch,
    direct_invoke: DirectInvoke,
    c_typed_abi: CTypedAbi,
}

fn generated_events_header() -> String {
    "// @generated by flare-im-core-sdk-xtask\n// Source: bindings/contract/events.json\n"
        .to_string()
}

fn render_tauri_event_emit() -> String {
    [
        generated_events_header().as_str(),
        "use flare_im_core_engine::event::SdkEvent;\n",
        "use tauri::{AppHandle, Emitter};\n",
        "use crate::convert::sdk_event_to_tauri;\n",
        "/// Forward a core [`SdkEvent`] using the contract event names.\n",
        "pub fn emit_sdk_event<R: tauri::Runtime>(app: &AppHandle<R>, ev: &SdkEvent) -> bool {\n",
        "    if let Some((name, payload)) = sdk_event_to_tauri(ev) {\n",
        "        return app.emit(&name, payload).is_ok();\n",
        "    }\n",
        "    false\n",
        "}\n",
    ]
    .concat()
}

fn read_json<T>(dir: &Path, name: &str) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let path = dir.join(name);
    let data = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&data).with_context(|| format!("failed to parse {}", path.display()))
}

fn require_non_empty(label: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("{label} must not be empty");
    }
    Ok(())
}

fn ensure_unique<T, I>(label: &str, values: I) -> Result<()>
where
    T: ToString,
    I: IntoIterator<Item = T>,
{
    let mut seen = BTreeSet::<String>::new();
    let mut duplicates = BTreeSet::<String>::new();
    for value in values {
        let value = value.to_string();
        if !seen.insert(value.clone()) {
            duplicates.insert(value);
        }
    }
    if !duplicates.is_empty() {
        let joined = duplicates
            .into_iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        bail!("{label} contains duplicate values: {joined}");
    }
    Ok(())
}

fn ensure_no_removed_contract_aliases<'a, I>(label: &str, values: I) -> Result<()>
where
    I: IntoIterator<Item = &'a str>,
{
    let removed_prefixes = ["events.", "messages.", "conversations.", "capabilities."];
    let removed_ids = ["media.get_file_url", "sync.set_conversation_input_state"];
    let offenders = values
        .into_iter()
        .filter(|api_id| {
            removed_ids.contains(api_id)
                || removed_prefixes
                    .iter()
                    .any(|prefix| api_id.starts_with(prefix))
        })
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if !offenders.is_empty() {
        bail!(
            "{label} contains removed compatibility ids; use singular canonical contract ids instead: {}",
            offenders.join(", ")
        );
    }
    Ok(())
}

fn c_api_entries(value: Option<&Value>) -> Vec<(String, Option<String>)> {
    let Some(value) = value else {
        return Vec::new();
    };
    let values = match value {
        Value::Array(items) => items.iter().collect::<Vec<_>>(),
        other => vec![other],
    };

    values
        .into_iter()
        .filter_map(Value::as_str)
        .filter_map(|item| {
            let (symbol, dispatch) = item
                .split_once(':')
                .map_or((item, None), |(symbol, dispatch)| (symbol, Some(dispatch)));
            (!symbol.is_empty()).then(|| (symbol.to_string(), dispatch.map(str::to_string)))
        })
        .collect()
}

fn c_symbol_runtime_group(symbol: &str) -> String {
    let channel = symbol
        .strip_prefix("flare_")
        .unwrap_or(symbol)
        .strip_suffix("_json")
        .unwrap_or(symbol);
    if channel == "message_build" {
        return "message_build".to_string();
    }
    channel.replace("_dispatch", "")
}

#[derive(Debug, Deserialize)]
struct Manifest {
    #[serde(rename = "contractVersion")]
    contract_version: String,
}

#[derive(Debug, Deserialize)]
struct Apis {
    #[serde(rename = "apiContractVersion")]
    api_contract_version: String,
    modules: Vec<ApiModule>,
}

#[derive(Debug, Deserialize)]
struct ApiModule {
    #[allow(dead_code)]
    id: String,
    methods: Vec<ApiMethod>,
}

#[derive(Debug, Deserialize)]
struct ApiMethod {
    id: String,
    #[serde(default)]
    core: Option<String>,
    #[serde(default)]
    c: Option<Value>,
    #[serde(default)]
    tauri: Option<String>,
    #[serde(default)]
    dev_only: bool,
}

#[derive(Debug, Deserialize)]
struct Events {
    #[serde(rename = "eventContractVersion")]
    event_contract_version: String,
    events: Vec<Event>,
}

#[derive(Debug, Deserialize)]
struct Event {
    id: String,
    #[serde(rename = "cCode")]
    c_code: i32,
    #[serde(rename = "cCodeName")]
    c_code_name: String,
    #[serde(default)]
    tauri: Option<String>,
}

impl Event {
    /// 事件名是 `scheme://name`：消息类在 `im://`，链路状态在 `connection://`，接入点在 `access://`。
    fn is_tauri_route(&self) -> bool {
        self.tauri.as_deref().is_some_and(|name| {
            ["im://", "connection://", "access://"]
                .iter()
                .any(|scheme| name.starts_with(scheme))
        })
    }
}

#[derive(Debug, Deserialize)]
struct Errors {
    #[serde(rename = "errorContractVersion")]
    error_contract_version: String,
    #[serde(rename = "cAbi")]
    c_abi: CAbiErrors,
}

#[derive(Debug, Deserialize)]
struct CAbiErrors {
    codes: Vec<CAbiErrorCode>,
}

#[derive(Debug, Deserialize)]
struct CAbiErrorCode {
    name: String,
    code: i32,
    #[serde(default)]
    meaning: String,
    #[serde(default, rename = "coreCodes")]
    core_codes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Dispatch {
    groups: Vec<DispatchGroup>,
}

#[derive(Debug, Deserialize)]
struct DispatchGroup {
    id: String,
    receiver: DispatchReceiver,
    #[serde(rename = "dispatch_fn")]
    dispatch_fn: String,
    #[serde(rename = "is_fn")]
    is_fn: String,
    #[serde(rename = "ops_const")]
    ops_const: String,
    #[serde(default)]
    op_from_request: bool,
    #[serde(default)]
    extra_receivers: Vec<DispatchExtraReceiver>,
    operations: Vec<DispatchOperation>,
}

#[derive(Debug, Deserialize)]
struct DispatchReceiver {
    binding: String,
}

#[derive(Debug, Deserialize)]
struct DispatchExtraReceiver {
    name: String,
    binding: String,
}

#[derive(Debug, Deserialize)]
struct DispatchOperation {
    op: String,
    method: String,
    #[serde(default)]
    args: Vec<Value>,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    fields: BTreeMap<String, String>,
    #[serde(default)]
    aliases: Option<Vec<String>>,
    #[serde(default)]
    cfg: Option<String>,
}

#[derive(Debug, Default)]
struct DispatchArg {
    name: String,
    kind: String,
    wire: Option<String>,
    pass: Option<String>,
    default: Option<i64>,
    min: Option<i64>,
    value: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct DirectInvoke {
    routes: Vec<DirectInvokeRoute>,
}

#[derive(Debug, Deserialize)]
struct DirectInvokeRoute {
    route: String,
    result: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    json_expr: Option<String>,
    #[serde(default)]
    skip_client: bool,
    #[serde(default)]
    cfg: Option<String>,
    #[serde(default)]
    dev_only: bool,
}

impl DirectInvokeRoute {
    fn cfg_condition(&self) -> Option<&str> {
        self.cfg.as_deref().or(if self.dev_only {
            Some("feature = \"dev-test-token\"")
        } else {
            None
        })
    }
}

#[derive(Debug, Deserialize)]
struct CTypedAbi {
    exports: Vec<CTypedAbiExport>,
}

#[derive(Debug, Deserialize)]
struct CTypedAbiExport {
    symbol: String,
    kind: String,
    #[serde(default)]
    api_id: Option<String>,
    #[serde(default)]
    args: Vec<CTypedAbiArg>,
}

#[derive(Debug, Deserialize)]
struct CTypedAbiArg {
    name: String,
    #[serde(rename = "type")]
    arg_type: String,
    #[serde(default)]
    json_key: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_message_typed_abi_uses_raw_im_message_params() {
        let lines = render_c_typed_params_build(
            &[CTypedAbiArg {
                name: "message_json".to_string(),
                arg_type: "json_message".to_string(),
                json_key: None,
            }],
            true,
        )
        .join("\n");

        assert!(lines.contains("serde_json::to_string(&message)"));
        assert!(!lines.contains("messageJson"));
        assert!(!lines.contains("serde_json::json!"));
    }

    #[test]
    fn upload_options_typed_abi_forwards_every_option() {
        // An avatar upload that loses `purpose` lands as a private file behind a signed link.
        let prelude = abi::render_upload_options_prelude("options_json");
        for field in [
            "opts.chunk_size",
            "opts.purpose.as_str()",
            "opts.transfer_id",
        ] {
            assert!(prelude.contains(field), "typed ABI drops {field}");
        }
    }
}
