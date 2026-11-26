use anyhow::{Context, Result, bail};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use super::{
    emit_bridge_files, emit_doc_files, emit_expanded_client_spec_file, emit_platform_adapter_files,
    emit_platform_api_files, emit_platform_contract_files, emit_sdk_contract_files,
    emit_typescript_adapter_files, emit_typescript_contract_files, emit_wire_boundaries,
    snapshot::{GENERATED_OUTPUT_PATHS, generated_output_snapshot, should_skip_snapshot_file},
};
use crate::context::core_root;

/// `check` never writes the SDK tree: it regenerates into a scratch copy and compares.
pub(crate) fn run_codegen(root: &Path, check: bool) -> Result<()> {
    if check {
        check_codegen(root)
    } else {
        emit_all(root)
    }
}

fn emit_all(root: &Path) -> Result<()> {
    emit_expanded_client_spec_file(root, false)?;
    emit_doc_files(root, false)?;
    emit_platform_contract_files(root, false)?;
    emit_sdk_contract_files(root, false)?;
    emit_platform_api_files(root, false)?;
    emit_platform_adapter_files(root, false)?;
    emit_typescript_contract_files(root, false)?;
    emit_typescript_adapter_files(root, false)?;
    emit_bridge_files(root, false)?;
    emit_wire_boundaries(root, false)
}

fn check_codegen(root: &Path) -> Result<()> {
    let scratch = ScratchSdk::copy_of(root)?;
    emit_all(&scratch.sdk)?;
    let drifted = drifted_paths(root, &scratch.sdk)?;
    if !drifted.is_empty() {
        let details = drifted.join("\n  - ");
        bail!(
            "generated outputs drifted ({} files); run `cargo xtask codegen` and review the results:\n  - {details}",
            drifted.len()
        );
    }
    Ok(())
}

/// Paths whose generated content differs, that the generator would add or remove, or that sit
/// under a `generated/` directory without being produced by the generator.
fn drifted_paths(root: &Path, expected_root: &Path) -> Result<Vec<String>> {
    let actual = generated_output_snapshot(root)?;
    let expected = generated_output_snapshot(expected_root)?;
    let mut drifted = BTreeSet::new();
    for key in actual.keys().chain(expected.keys()) {
        match (actual.get(key), expected.get(key)) {
            (Some(_), None) if under_generated_dir(key) => {
                drifted.insert(format!("{} (not produced by the generator)", key.display()));
            }
            (a, e) if a != e => {
                drifted.insert(key.display().to_string());
            }
            _ => {}
        }
    }
    Ok(drifted.into_iter().collect())
}

fn under_generated_dir(path: &Path) -> bool {
    path.starts_with("packages")
        && path
            .components()
            .any(|part| part.as_os_str() == "generated")
}

/// A throwaway SDK tree beside a link to the real engine, so generators resolve the same inputs.
/// Package `generated/` directories start empty: whatever the generator leaves out is not its own.
struct ScratchSdk {
    base: PathBuf,
    sdk: PathBuf,
}

impl ScratchSdk {
    fn copy_of(root: &Path) -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let base = std::env::temp_dir().join(format!(
            "flare-codegen-check-{}-{stamp}",
            std::process::id()
        ));
        let scratch = Self {
            sdk: base.join("flare-im-core-sdk"),
            base,
        };
        fs::create_dir_all(&scratch.sdk)
            .with_context(|| format!("failed to create {}", scratch.sdk.display()))?;
        link_dir(&core_root(root), &scratch.base.join("flare-im-core-engine"))?;
        for rel in std::iter::once("sdk-spec").chain(GENERATED_OUTPUT_PATHS.iter().copied()) {
            copy_tree(
                &root.join(rel),
                &scratch.sdk.join(rel),
                rel.starts_with("packages"),
            )?;
        }
        Ok(scratch)
    }
}

impl Drop for ScratchSdk {
    fn drop(&mut self) {
        // remove_dir_all removes the engine link itself, never what it points at.
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn copy_tree(from: &Path, to: &Path, drop_generated: bool) -> Result<()> {
    if should_skip_snapshot_file(from)
        || (drop_generated && from.file_name().is_some_and(|name| name == "generated"))
    {
        return Ok(());
    }
    let meta = match fs::symlink_metadata(from) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to stat {}", from.display()));
        }
    };
    if meta.is_dir() {
        fs::create_dir_all(to).with_context(|| format!("failed to create {}", to.display()))?;
        for entry in
            fs::read_dir(from).with_context(|| format!("failed to read {}", from.display()))?
        {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), drop_generated)?;
        }
    } else if meta.is_file() {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, to).with_context(|| format!("failed to copy {}", from.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)
        .with_context(|| format!("failed to link {}", link.display()))
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) -> Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
        .with_context(|| format!("failed to link {}", link.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reverse check: a corrupted generated file fails `check` and is left exactly as it was.
    #[test]
    fn check_reports_drift_without_rewriting_the_tree() {
        let real = crate::context::workspace_root().unwrap();
        // The check runs against a copy, so the test never touches the working tree either.
        let fixture = ScratchSdk::copy_of(&real).unwrap();
        emit_all(&fixture.sdk).unwrap();
        run_codegen(&fixture.sdk, true).expect("freshly generated tree passes the check");

        let rel =
            "packages/flare-core-typescript-sdk/src/generated/adapter/module/DefaultSyncApi.ts";
        let target = fixture.sdk.join(rel);
        let corrupted = "// hand edit\n";
        fs::write(&target, corrupted).unwrap();
        let stray = fixture
            .sdk
            .join("packages/flare-core-typescript-sdk/src/generated/adapter/module/HandWritten.ts");
        fs::write(&stray, "export {};\n").unwrap();

        let error = run_codegen(&fixture.sdk, true).unwrap_err().to_string();
        assert!(
            error.contains(rel),
            "drift report names the corrupted file: {error}"
        );
        assert!(
            error.contains("HandWritten.ts (not produced by the generator)"),
            "drift report names the stray file: {error}"
        );
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            corrupted,
            "check rewrote the file"
        );
        assert!(stray.is_file(), "check removed the stray file");
    }
}
