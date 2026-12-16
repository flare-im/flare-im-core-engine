mod builder_codecs;
mod core_contract;
mod enterprise_compliance;
mod golden;
mod im_capability_gaps;
mod multidevice_state;
mod network_reconnect;
mod observability;
mod performance;
mod spec;
mod structure;

use std::path::Path;

use anyhow::{Result, bail};

use crate::fs_util::{run_command, run_optional_command};

pub(crate) fn fail(errors: &mut Vec<String>, message: impl Into<String>) {
    errors.push(message.into());
}

pub(crate) fn emit_errors(prefix: &str, errors: Vec<String>) -> Result<()> {
    if errors.is_empty() {
        return Ok(());
    }
    for error in &errors {
        eprintln!("{prefix}: {error}");
    }
    bail!("{prefix}: {} error(s)", errors.len())
}

pub(crate) use builder_codecs::verify_builder_request_codecs;
pub(crate) use core_contract::verify_core_contract;
pub(crate) use enterprise_compliance::verify_enterprise_compliance_gate;
pub(crate) use golden::verify_golden_contracts;
pub(crate) use im_capability_gaps::{
    verify_channel_capability_gate, verify_e2ee_contract_gate, verify_media_processing_gate,
};
pub(crate) use multidevice_state::verify_multidevice_state_gate;
pub(crate) use network_reconnect::verify_network_reconnect_gate;
pub(crate) use observability::verify_observability_gate;
pub(crate) use performance::verify_performance_gate;
pub(crate) use spec::verify_spec;
pub(crate) use structure::verify_structure;

pub(crate) fn verify_operational_gates(root: &Path) -> Result<()> {
    verify_multidevice_state_gate(root)?;
    verify_network_reconnect_gate(root)?;
    verify_observability_gate(root)?;
    verify_performance_gate(root)?;
    verify_e2ee_contract_gate(root)?;
    verify_enterprise_compliance_gate(root)?;
    verify_channel_capability_gate(root)?;
    verify_media_processing_gate(root)?;
    verify_structure(root)?;
    Ok(())
}

pub(crate) fn check_platform_packages(root: &Path) -> Result<()> {
    let ts_sdk = root.join("packages/flare-core-typescript-sdk");
    run_command(&ts_sdk, "npm", &["run", "build"])?;
    run_command(&ts_sdk, "npm", &["test"])?;
    run_command(
        &root.join("packages/flare-core-plugin-vue-ui"),
        "npm",
        &["run", "typecheck"],
    )?;
    let flutter = root.join("packages/flare-core-flutter-sdk");
    run_command(&flutter, "dart", &["pub", "get"])?;
    run_command(&flutter, "dart", &["analyze"])?;
    run_command(&flutter, "dart", &["test"])?;
    run_command(
        &root.join("packages/flare-core-apple-sdk"),
        "swift",
        &["build"],
    )?;
    run_optional_command(
        &root.join("packages/flare-core-harmony-cangjie-sdk"),
        "cjpm",
        &["build"],
        "skip Cangjie build: cjpm not found",
    )?;
    run_optional_command(
        &root.join("packages/flare-core-harmony-arkts-sdk"),
        "ohpm",
        &["install", "--offline"],
        "skip ArkTS package install: ohpm not found",
    )?;
    Ok(())
}
