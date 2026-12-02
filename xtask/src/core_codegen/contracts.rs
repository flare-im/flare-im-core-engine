use super::*;

impl Contracts {
    pub(super) fn load(root: &Path) -> Result<Self> {
        let dir = root.join("bindings/contract");
        Ok(Self {
            manifest: read_json(&dir, "manifest.json")?,
            apis: read_json(&dir, "apis.json")?,
            events: read_json(&dir, "events.json")?,
            errors: read_json(&dir, "errors.json")?,
            dispatch: read_json(&dir, "dispatch.json")?,
            direct_invoke: read_json(&dir, "direct_invoke.json")?,
            c_typed_abi: read_json(&dir, "c_typed_abi.json")?,
        })
    }

    pub(super) fn verify(&self) -> Result<()> {
        require_non_empty("manifest.contractVersion", &self.manifest.contract_version)?;
        require_non_empty("apis.apiContractVersion", &self.apis.api_contract_version)?;
        require_non_empty(
            "events.eventContractVersion",
            &self.events.event_contract_version,
        )?;
        require_non_empty(
            "errors.errorContractVersion",
            &self.errors.error_contract_version,
        )?;

        let api_ids = self.api_ids();
        ensure_unique("apis.json method ids", api_ids.iter().map(String::as_str))?;
        ensure_no_removed_contract_aliases(
            "apis.json method ids",
            api_ids.iter().map(String::as_str),
        )?;

        let event_ids = self
            .events
            .events
            .iter()
            .map(|event| event.id.as_str())
            .collect::<Vec<_>>();
        ensure_unique("events.json event ids", event_ids)?;
        let event_codes = self
            .events
            .events
            .iter()
            .map(|event| event.c_code)
            .collect::<Vec<_>>();
        ensure_unique("events.json C event codes", event_codes)?;

        let error_codes = self.errors.c_abi.codes.as_slice();
        ensure_unique(
            "errors.json error names",
            error_codes.iter().map(|item| item.name.as_str()),
        )?;
        ensure_unique(
            "errors.json error codes",
            error_codes.iter().map(|item| item.code),
        )?;

        let dispatch_groups = self.verify_dispatch_groups()?;

        ensure_unique(
            "direct_invoke.json routes",
            self.direct_invoke
                .routes
                .iter()
                .map(|route| route.route.as_str()),
        )?;
        ensure_no_removed_contract_aliases(
            "direct_invoke.json routes",
            self.direct_invoke
                .routes
                .iter()
                .map(|route| route.route.as_str()),
        )?;

        for method in self.apis.modules.iter().flat_map(|module| &module.methods) {
            for (symbol, dispatch_op) in c_api_entries(method.c.as_ref()) {
                let Some(dispatch_op) = dispatch_op else {
                    continue;
                };
                let group = c_symbol_runtime_group(&symbol);
                let Some(ops) = dispatch_groups.get(&group) else {
                    bail!(
                        "apis.json method {} references unknown C dispatch group {group:?} via {symbol:?}",
                        method.id
                    );
                };
                if !ops.contains(&dispatch_op) {
                    bail!(
                        "apis.json method {} references missing dispatch op {group}.{dispatch_op}",
                        method.id
                    );
                }
            }
        }

        for export in &self.c_typed_abi.exports {
            if let Some(api_id) = &export.api_id
                && !api_ids.contains(api_id)
            {
                bail!(
                    "c_typed_abi.json export {} references missing api_id {api_id}",
                    export.symbol
                );
            }
        }

        Ok(())
    }

    fn verify_dispatch_groups(&self) -> Result<BTreeMap<String, BTreeSet<String>>> {
        let mut dispatch_groups = BTreeMap::<String, BTreeSet<String>>::new();
        for group in &self.dispatch.groups {
            let mut names = Vec::new();
            for operation in &group.operations {
                if operation
                    .aliases
                    .as_ref()
                    .is_some_and(|aliases| !aliases.is_empty())
                {
                    bail!(
                        "dispatch.json group {} contains removed compatibility aliases on op {}",
                        group.id,
                        operation.op
                    );
                }
                names.push(operation.op.clone());
            }
            ensure_unique(
                &format!("dispatch.json group {} operation names", group.id),
                names.iter().map(String::as_str),
            )?;
            dispatch_groups.insert(group.id.clone(), names.into_iter().collect());
        }
        ensure_unique(
            "dispatch.json group ids",
            self.dispatch.groups.iter().map(|group| group.id.as_str()),
        )?;

        Ok(dispatch_groups)
    }

    pub(super) fn api_ids(&self) -> BTreeSet<String> {
        self.apis
            .modules
            .iter()
            .flat_map(|module| module.methods.iter().map(|method| method.id.clone()))
            .collect()
    }

    pub(super) fn write_contract_outputs(&self, root: &Path, check: bool) -> Result<()> {
        write_generated_outputs(self.contract_outputs(root)?, check, "cargo xtask codegen")
    }

    pub(super) fn contract_outputs(&self, root: &Path) -> Result<Vec<GeneratedOutput>> {
        Ok(vec![
            GeneratedOutput {
                path: root.join("bindings/shared/src/generated/contract.rs"),
                content: rustfmt_generated_rust(&self.render_runtime_contract())?,
            },
            GeneratedOutput {
                path: root.join("bindings/c/src/generated/events.rs"),
                content: rustfmt_generated_rust(&self.render_c_events())?,
            },
            GeneratedOutput {
                path: root.join("bindings/c/src/generated/errors.rs"),
                content: rustfmt_generated_rust(&self.render_c_errors())?,
            },
            GeneratedOutput {
                path: root.join("bindings/uniffi/src/generated/types.rs"),
                content: rustfmt_generated_rust(&self.render_uniffi_types())?,
            },
            GeneratedOutput {
                path: root.join("bindings/c/src/generated/contract.rs"),
                content: rustfmt_generated_rust(&self.render_platform_contract("c"))?,
            },
            GeneratedOutput {
                path: root.join("bindings/wasm/src/generated/contract.rs"),
                content: rustfmt_generated_rust(&self.render_platform_contract("wasm"))?,
            },
            GeneratedOutput {
                path: root.join("bindings/tauri/src/generated/contract.rs"),
                content: rustfmt_generated_rust(&self.render_platform_contract("tauri"))?,
            },
            GeneratedOutput {
                path: root.join("bindings/uniffi/src/generated/contract.rs"),
                content: rustfmt_generated_rust(&self.render_platform_contract("uniffi"))?,
            },
            GeneratedOutput {
                path: root.join("bindings/shared/src/generated/mod.rs"),
                content: rustfmt_generated_rust(&render_shared_generated_mod())?,
            },
            GeneratedOutput {
                path: root.join("bindings/c/src/generated/mod.rs"),
                content: rustfmt_generated_rust(&render_generated_mod(&[
                    "client_config",
                    "contract",
                    "events",
                    "errors",
                    "json_dispatch",
                    "invoke",
                    "typed_abi",
                ]))?,
            },
            GeneratedOutput {
                path: root.join("bindings/uniffi/src/generated/mod.rs"),
                content: rustfmt_generated_rust(&render_generated_mod(&[
                    "client_config",
                    "contract",
                    "types",
                    "invoke",
                    "events",
                ]))?,
            },
            GeneratedOutput {
                path: root.join("bindings/wasm/src/generated/mod.rs"),
                content: rustfmt_generated_rust(&render_generated_mod(&[
                    "client_config",
                    "contract",
                    "bindings",
                    "events",
                ]))?,
            },
            GeneratedOutput {
                path: root.join("bindings/tauri/src/generated/mod.rs"),
                content: rustfmt_generated_rust(&render_generated_mod(&[
                    "contract",
                    "event_emit",
                    "handler",
                    "invoke",
                ]))?,
            },
        ])
    }

    pub(super) fn render_runtime_contract(&self) -> String {
        let api_operations = self.api_operations();
        let build_ops = message_build_ops(&api_operations);
        let mut lines = vec![
            contract_header().to_string(),
            "#![allow(dead_code)]".to_string(),
            String::new(),
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]".to_string(),
            "pub struct ApiOperation { pub id: &'static str, pub module: &'static str, pub core: Option<&'static str>, pub c_symbol: Option<&'static str>, pub c_dispatch_op: Option<&'static str>, pub tauri: Option<&'static str>, pub dev_only: bool }".to_string(),
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]".to_string(),
            "pub struct MessageBuildCatalogEntry { pub op: &'static str, pub method: &'static str, pub stability: &'static str, pub source_operation: &'static str }".to_string(),
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]".to_string(),
            "pub struct EventDescriptor { pub id: &'static str, pub c_code: i32, pub c_code_name: &'static str, pub tauri: Option<&'static str> }".to_string(),
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]".to_string(),
            "pub struct ErrorCode { pub name: &'static str, pub code: i32, pub meaning: &'static str }".to_string(),
            String::new(),
            format!("pub const BINDING_CONTRACT_VERSION: &str = {};", rust_string_literal(&self.manifest.contract_version)),
            format!("pub const API_CONTRACT_VERSION: &str = {};", rust_string_literal(&self.apis.api_contract_version)),
            format!("pub const EVENT_CONTRACT_VERSION: &str = {};", rust_string_literal(&self.events.event_contract_version)),
            format!("pub const ERROR_CONTRACT_VERSION: &str = {};", rust_string_literal(&self.errors.error_contract_version)),
            String::new(),
            "pub const API_OPERATIONS: &[ApiOperation] = &[".to_string(),
        ];
        for row in &api_operations {
            lines.push(format!(
                "ApiOperation {{ id: {}, module: {}, core: {}, c_symbol: {}, c_dispatch_op: {}, tauri: {}, dev_only: {} }},",
                rust_string_literal(&row.id),
                rust_string_literal(&row.module),
                rust_option_string(row.core.as_deref()),
                rust_option_string(row.c_symbol.as_deref()),
                rust_option_string(row.c_dispatch_op.as_deref()),
                rust_option_string(row.tauri.as_deref()),
                row.dev_only,
            ));
        }
        lines.extend(
            [
                "];",
                "",
                "pub const MESSAGE_BUILD_OPS: &[MessageBuildCatalogEntry] = &[",
            ]
            .into_iter()
            .map(str::to_string),
        );
        for row in &build_ops {
            lines.push(format!(
                "MessageBuildCatalogEntry {{ op: {}, method: {}, stability: \"stable\", source_operation: {} }},",
                rust_string_literal(&row.op),
                rust_string_literal(&row.method),
                rust_string_literal(&row.source_operation),
            ));
        }
        lines.extend(
            [
                "];",
                "",
                "pub const EVENT_DESCRIPTORS: &[EventDescriptor] = &[",
            ]
            .into_iter()
            .map(str::to_string),
        );
        for event in &self.events.events {
            lines.push(format!(
                "EventDescriptor {{ id: {}, c_code: {}, c_code_name: {}, tauri: {} }},",
                rust_string_literal(&event.id),
                event.c_code,
                rust_string_literal(&event.c_code_name),
                rust_option_string(event.tauri.as_deref()),
            ));
        }
        lines.extend(
            ["];", "", "pub const ERROR_CODES: &[ErrorCode] = &["]
                .into_iter()
                .map(str::to_string),
        );
        for error in &self.errors.c_abi.codes {
            lines.push(format!(
                "ErrorCode {{ name: {}, code: {}, meaning: {} }},",
                rust_string_literal(&error.name),
                error.code,
                rust_string_literal(&error.meaning),
            ));
        }
        lines.extend(["];", ""].into_iter().map(str::to_string));
        lines.join("\n")
    }

    pub(super) fn render_platform_contract(&self, platform: &str) -> String {
        let api_operations = self.api_operations();
        let mut lines = vec![
            contract_header().to_string(),
            "#![allow(dead_code)]".to_string(),
            String::new(),
            format!(
                "pub const PLATFORM_BINDING: &str = {};",
                rust_string_literal(platform)
            ),
            format!(
                "pub const BINDING_CONTRACT_VERSION: &str = {};",
                rust_string_literal(&self.manifest.contract_version)
            ),
            String::new(),
        ];
        match platform {
            "c" => self.render_c_platform_contract(&mut lines),
            "tauri" => self.render_tauri_platform_contract(&mut lines, &api_operations),
            "wasm" => self.render_operation_platform_contract(
                &mut lines,
                "WASM_CANONICAL_OPERATIONS",
                &api_operations,
            ),
            "uniffi" => self.render_operation_platform_contract(
                &mut lines,
                "UNIFFI_CANONICAL_OPERATIONS",
                &api_operations,
            ),
            _ => {}
        }
        lines.extend(
            ["", "pub const EVENT_CODES: &[(&str, i32)] = &["]
                .into_iter()
                .map(str::to_string),
        );
        for event in &self.events.events {
            lines.push(format!(
                "({}, {}),",
                rust_string_literal(&event.id),
                event.c_code
            ));
        }
        lines.extend(
            ["];", "", "pub const ERROR_CODES: &[(&str, i32)] = &["]
                .into_iter()
                .map(str::to_string),
        );
        for error in &self.errors.c_abi.codes {
            lines.push(format!(
                "({}, {}),",
                rust_string_literal(&error.name),
                error.code
            ));
        }
        lines.extend(["];", ""].into_iter().map(str::to_string));
        lines.join("\n")
    }

    pub(super) fn render_c_platform_contract(&self, lines: &mut Vec<String>) {
        let mut symbols = BTreeSet::new();
        let mut dispatch_ops = Vec::new();
        for module in &self.apis.modules {
            for method in &module.methods {
                if method.dev_only {
                    continue;
                }
                for (symbol, dispatch) in c_api_entries(method.c.as_ref()) {
                    symbols.insert(symbol);
                    if let Some(dispatch) = dispatch {
                        dispatch_ops.push((method.id.clone(), dispatch));
                    }
                }
            }
        }
        dispatch_ops.sort();
        lines.push("pub const C_API_SYMBOLS: &[&str] = &[".to_string());
        for symbol in symbols {
            lines.push(format!("{},", rust_string_literal(&symbol)));
        }
        lines.extend(
            ["];", "", "pub const C_DISPATCH_OPS: &[(&str, &str)] = &["]
                .into_iter()
                .map(str::to_string),
        );
        for (api_id, dispatch) in dispatch_ops {
            lines.push(format!(
                "({}, {}),",
                rust_string_literal(&api_id),
                rust_string_literal(&dispatch)
            ));
        }
        lines.push("];".to_string());
    }

    pub(super) fn render_tauri_platform_contract(
        &self,
        lines: &mut Vec<String>,
        api_operations: &[ApiOperationRow],
    ) {
        let commands = api_operations
            .iter()
            .filter(|op| !op.dev_only)
            .filter_map(|op| op.tauri.as_deref())
            .filter(|tauri| tauri.starts_with("sdk_"))
            .collect::<BTreeSet<_>>();
        lines.push("pub const TAURI_COMMANDS: &[&str] = &[".to_string());
        for command in commands {
            lines.push(format!("{},", rust_string_literal(command)));
        }
        lines.push("];".to_string());
    }

    pub(super) fn render_operation_platform_contract(
        &self,
        lines: &mut Vec<String>,
        const_name: &str,
        api_operations: &[ApiOperationRow],
    ) {
        if const_name == "WASM_CANONICAL_OPERATIONS" {
            lines.push("pub const WASM_ACCEPTS_OPERATION_INVOKE: bool = true;".to_string());
        }
        lines.push(format!("pub const {const_name}: &[&str] = &["));
        for op in api_operations.iter().filter(|op| !op.dev_only) {
            lines.push(format!("{},", rust_string_literal(&op.id)));
        }
        lines.push("];".to_string());
    }

    pub(super) fn render_c_events(&self) -> String {
        let mut lines = vec![
            c_events_header().to_string(),
            "#![allow(dead_code)]".to_string(),
            String::new(),
            "pub const FLARE_EVENT_UNKNOWN: i32 = 0;".to_string(),
        ];
        for event in &self.events.events {
            lines.push(format!(
                "pub const {}: i32 = {};",
                event.c_code_name, event.c_code
            ));
        }
        lines.extend(
            [
                "",
                "pub fn event_code_by_id(id: &str) -> i32 {",
                "    use crate::generated::contract::EVENT_CODES;",
                "    EVENT_CODES",
                "        .iter()",
                "        .find_map(|(event_id, code)| (*event_id == id).then_some(*code))",
                "        .unwrap_or(FLARE_EVENT_UNKNOWN)",
                "}",
                "",
            ]
            .into_iter()
            .map(str::to_string),
        );
        lines.join("\n")
    }

    pub(super) fn render_c_errors(&self) -> String {
        let mut lines = vec![
            c_errors_header().to_string(),
            "#![allow(dead_code)]".to_string(),
            String::new(),
        ];
        for error in &self.errors.c_abi.codes {
            lines.push(format!("pub const {}: i32 = {};", error.name, error.code));
        }
        lines.extend(
            [
                "",
                "pub fn error_code_to_c(code: flare_im_core_engine::ErrorCode) -> i32 {",
                "    use flare_im_core_engine::ErrorCode;",
                "    match code {",
            ]
            .into_iter()
            .map(str::to_string),
        );
        let mut mapping = BTreeMap::<String, String>::new();
        for error in &self.errors.c_abi.codes {
            for core in &error.core_codes {
                mapping
                    .entry(core.clone())
                    .or_insert_with(|| error.name.clone());
            }
        }
        for (core, name) in mapping {
            lines.push(format!("ErrorCode::{core} => {name},"));
        }
        lines.extend(
            ["_ => FLARE_ERR_INTERNAL,", "}", "}", ""]
                .into_iter()
                .map(str::to_string),
        );
        lines.join("\n")
    }

    pub(super) fn render_uniffi_types(&self) -> String {
        let mut lines = vec![
            contract_header().to_string(),
            "#![allow(dead_code)]".to_string(),
            String::new(),
            "/// Stable C ABI error codes mirrored for UniFFI consumers.".to_string(),
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]".to_string(),
            "pub enum BindingErrorCode {".to_string(),
        ];
        for error in &self.errors.c_abi.codes {
            lines.push(format!(
                "{} = {},",
                uniffi_error_variant(&error.name),
                error.code
            ));
        }
        lines.extend(
            [
                "}",
                "",
                "/// Canonical SDK event ids for UniFFI consumers.",
                "#[derive(Debug, Clone, Copy, PartialEq, Eq)]",
                "pub enum BindingEventId {",
            ]
            .into_iter()
            .map(str::to_string),
        );
        for event in &self.events.events {
            lines.push(format!("{},", uniffi_event_variant(&event.id)));
        }
        lines.extend(["}", ""].into_iter().map(str::to_string));
        lines.join("\n")
    }

    pub(super) fn api_operations(&self) -> Vec<ApiOperationRow> {
        let mut rows = Vec::new();
        for module in &self.apis.modules {
            for method in &module.methods {
                let (c_symbol, c_dispatch_op) = c_api_first_parts(method.c.as_ref());
                rows.push(ApiOperationRow {
                    id: method.id.clone(),
                    module: module.id.clone(),
                    core: method.core.clone(),
                    c_symbol,
                    c_dispatch_op,
                    tauri: method.tauri.clone(),
                    dev_only: method.dev_only,
                });
            }
        }
        rows
    }
}
