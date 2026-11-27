//! The crate a build compiles: Core's own FFI and wasm crates by default, or the package that
//! `--manifest-path` / `--package` name. The placed artifacts keep Core's file names either way.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// `--manifest-path <Cargo.toml>` and `--package <name>` as given on the command line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PackageArgs {
    pub manifest: Option<PathBuf>,
    pub package: Option<String>,
}

impl PackageArgs {
    /// Takes the two options out of `args` and leaves the build modes.
    pub fn take(args: &[String]) -> Result<(Self, Vec<String>)> {
        let mut selected = Self::default();
        let mut modes = Vec::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .cloned()
                    .with_context(|| format!("{arg} needs a value"))
            };
            match arg.as_str() {
                "--manifest-path" => selected.manifest = Some(PathBuf::from(value()?)),
                "--package" => selected.package = Some(value()?),
                _ => modes.push(arg.clone()),
            }
        }
        if selected.manifest.is_some() && selected.package.is_none() {
            bail!("--manifest-path needs --package to name the crate it builds");
        }
        Ok((selected, modes))
    }

    pub fn is_selected(&self) -> bool {
        self.package.is_some()
    }
}

/// One crate a step builds: where cargo finds it and the library file name it produces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BuiltCrate {
    pub manifest: PathBuf,
    pub package: String,
    /// The `[lib]` name: the stem of the files cargo writes.
    pub lib: String,
    /// The package directory, where wasm-pack runs.
    pub dir: PathBuf,
}

impl BuiltCrate {
    pub fn dynamic_lib(&self) -> String {
        if cfg!(target_os = "windows") {
            format!("{}.dll", self.lib)
        } else if cfg!(target_os = "macos") {
            format!("lib{}.dylib", self.lib)
        } else {
            format!("lib{}.so", self.lib)
        }
    }

    pub fn static_lib(&self) -> String {
        if cfg!(target_os = "windows") {
            format!("{}.lib", self.lib)
        } else {
            format!("lib{}.a", self.lib)
        }
    }

    /// The selected package, its library name read from `cargo metadata`.
    pub fn resolve(manifest: &Path, package: &str) -> Result<Self> {
        let output = Command::new("cargo")
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--manifest-path",
            ])
            .arg(manifest)
            .output()
            .with_context(|| format!("failed to run cargo metadata for {}", manifest.display()))?;
        if !output.status.success() {
            bail!(
                "cargo metadata failed for {}: {}",
                manifest.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let metadata: Metadata =
            serde_json::from_slice(&output.stdout).context("failed to parse cargo metadata")?;
        Self::from_metadata(manifest, package, metadata)
    }

    fn from_metadata(manifest: &Path, package: &str, metadata: Metadata) -> Result<Self> {
        let found = metadata
            .packages
            .into_iter()
            .find(|candidate| candidate.name == package)
            .with_context(|| format!("package {package} is not in {}", manifest.display()))?;
        let lib = found
            .targets
            .iter()
            .find(|target| target.kind.iter().any(|kind| kind == "cdylib"))
            .with_context(|| format!("package {package} has no cdylib target"))?;
        let dir = found
            .manifest_path
            .parent()
            .context("package manifest has no directory")?
            .to_path_buf();
        Ok(Self {
            manifest: manifest.to_path_buf(),
            package: package.to_owned(),
            lib: lib.name.replace('-', "_"),
            dir,
        })
    }
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetadataPackage>,
}

#[derive(Deserialize)]
struct MetadataPackage {
    name: String,
    manifest_path: PathBuf,
    targets: Vec<MetadataTarget>,
}

#[derive(Deserialize)]
struct MetadataTarget {
    name: String,
    kind: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn options_come_out_and_modes_stay() {
        let (selected, modes) = PackageArgs::take(&strings(&[
            "host",
            "--manifest-path",
            "/repo/x/Cargo.toml",
            "--package",
            "x-ffi",
            "ios-sim",
        ]))
        .expect("parse");
        assert_eq!(
            selected.manifest.as_deref(),
            Some(Path::new("/repo/x/Cargo.toml"))
        );
        assert_eq!(selected.package.as_deref(), Some("x-ffi"));
        assert_eq!(modes, strings(&["host", "ios-sim"]));
    }

    #[test]
    fn a_manifest_alone_or_a_missing_value_is_refused() {
        assert!(PackageArgs::take(&strings(&["--manifest-path", "/x/Cargo.toml"])).is_err());
        assert!(PackageArgs::take(&strings(&["host", "--package"])).is_err());
    }

    #[test]
    fn the_cdylib_target_names_the_built_files() {
        let metadata: Metadata = serde_json::from_value(serde_json::json!({
            "packages": [{
                "name": "x-ffi",
                "manifest_path": "/repo/x/rust/ffi/Cargo.toml",
                "targets": [{ "name": "x_ffi", "kind": ["cdylib", "staticlib", "rlib"] }],
            }],
        }))
        .expect("metadata");
        let built = BuiltCrate::from_metadata(Path::new("/repo/x/Cargo.toml"), "x-ffi", metadata)
            .expect("package");
        assert_eq!(built.lib, "x_ffi");
        assert_eq!(built.dir, Path::new("/repo/x/rust/ffi"));
        assert!(built.static_lib().contains("x_ffi"));
    }
}
