use super::*;

// Keep distributed Rust/C objects compatible with FlareCoreAppleSDK's iOS 15
// minimum. Without this, cc/openssl can inherit the installed SDK's version.
pub(super) const IOS_DEPLOYMENT_TARGET: &str = "15.0";
#[derive(Clone, Copy, Debug)]
pub(super) enum IosTarget {
    SimulatorArm64,
    SimulatorX86_64,
    DeviceArm64,
}

impl IosTarget {
    pub(super) fn triple(self) -> &'static str {
        match self {
            Self::SimulatorArm64 => "aarch64-apple-ios-sim",
            Self::SimulatorX86_64 => "x86_64-apple-ios",
            Self::DeviceArm64 => "aarch64-apple-ios",
        }
    }
}

pub(super) fn build_ios_staticlib(layout: &ArtifactLayout, target: IosTarget) -> Result<()> {
    ensure_macos("iOS staticlib builds")?;
    ensure_rust_target(target.triple())?;
    run_command_env(
        &layout.core_root,
        "cargo",
        &[
            "build",
            "--release",
            "--target",
            target.triple(),
            "--manifest-path",
            path_str(&layout.ffi.manifest)?,
            "-p",
            layout.ffi.package.as_str(),
            "--features",
            "quic",
        ],
        &[(
            "IPHONEOS_DEPLOYMENT_TARGET".into(),
            IOS_DEPLOYMENT_TARGET.into(),
        )],
    )?;
    let source = ios_staticlib_artifact(layout, target);
    verify_ios_deployment_target(&source)?;
    copy_file(
        &source,
        &layout
            .native_ios_dir
            .join(target.triple())
            .join(static_lib_name()),
    )?;
    if matches!(
        target,
        IosTarget::SimulatorArm64 | IosTarget::SimulatorX86_64 | IosTarget::DeviceArm64
    ) {
        copy_file(&source, &layout.flutter_ios_staticlib)?;
    }
    println!("[build] iOS {} -> {}", target.triple(), source.display());
    Ok(())
}

pub(super) fn verify_ios_deployment_target(path: &Path) -> Result<()> {
    let output = Command::new("otool")
        .arg("-l")
        .arg(path)
        .output()
        .with_context(|| format!("failed to inspect deployment target: {}", path.display()))?;
    if !output.status.success() {
        bail!(
            "otool failed while checking deployment target: {}",
            path.display()
        );
    }
    if !ios_otool_deployment_is_compatible(&String::from_utf8_lossy(&output.stdout)) {
        bail!(
            "iOS staticlib contains objects requiring newer than iOS {IOS_DEPLOYMENT_TARGET} or no deployment metadata: {}; rebuild through cargo xtask build",
            path.display()
        );
    }
    Ok(())
}

pub(super) fn ios_otool_deployment_is_compatible(output: &str) -> bool {
    let limit: Vec<u32> = IOS_DEPLOYMENT_TARGET
        .split('.')
        .map(|part| part.parse().expect("valid deployment target constant"))
        .collect();
    let limit = (
        limit[0],
        *limit.get(1).unwrap_or(&0),
        *limit.get(2).unwrap_or(&0),
    );
    let mut deployment_command = false;
    let mut found = false;
    for line in output.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.first() == Some(&"cmd") {
            deployment_command = matches!(
                fields.get(1),
                Some(&"LC_BUILD_VERSION" | &"LC_VERSION_MIN_IPHONEOS")
            );
        }
        if deployment_command && matches!(fields.first(), Some(&"minos" | &"version")) {
            let Some(raw) = fields.get(1) else {
                return false;
            };
            let version: Option<Vec<u32>> = raw.split('.').map(|part| part.parse().ok()).collect();
            let Some(version) = version else {
                return false;
            };
            if version.is_empty() || version.len() > 3 {
                return false;
            }
            let value = (
                version[0],
                *version.get(1).unwrap_or(&0),
                *version.get(2).unwrap_or(&0),
            );
            if value > limit {
                return false;
            }
            found = true;
        }
    }
    found
}

pub(super) fn ios_staticlib_artifact(layout: &ArtifactLayout, target: IosTarget) -> PathBuf {
    layout
        .target_dir
        .join(target.triple())
        .join("release")
        .join(layout.ffi.static_lib())
}

pub(super) fn create_ios_universal_staticlib(layout: &ArtifactLayout) -> Result<()> {
    ensure_macos("iOS universal staticlib builds")?;
    let arm = ios_staticlib_artifact(layout, IosTarget::SimulatorArm64);
    let x86 = ios_staticlib_artifact(layout, IosTarget::SimulatorX86_64);
    if !x86.is_file() {
        copy_file(&arm, &layout.flutter_ios_staticlib)?;
        return Ok(());
    }
    ensure_parent(&layout.flutter_ios_staticlib)?;
    run_command(
        &layout.core_root,
        "lipo",
        &[
            "-create",
            path_str(&arm)?,
            path_str(&x86)?,
            "-output",
            path_str(&layout.flutter_ios_staticlib)?,
        ],
    )
}

pub(super) fn verify_ios_staticlib(layout: &ArtifactLayout) -> Result<()> {
    if env::var("FLARE_SYNC_RUST_FFI_ON_BUILD").ok().as_deref() == Some("1")
        && (!layout.flutter_ios_staticlib.is_file()
            || !ios_staticlib_matches_current_sdk(&layout.flutter_ios_staticlib)?)
    {
        sync_ios_staticlib_for_current_sdk(layout)?;
    }
    require_file(
        &layout.flutter_ios_staticlib,
        "missing Rust static library required by iOS force_load; run `cargo xtask build ios-sim` or `cargo xtask build ios-device`",
    )?;
    if !ios_staticlib_has_required_arches(&layout.flutter_ios_staticlib)? {
        bail!(
            "Rust iOS staticlib does not contain required architecture(s) {}; rebuild with `cargo xtask build {}`: {}",
            expected_ios_arches().join(","),
            suggested_ios_build_mode(),
            layout.flutter_ios_staticlib.display()
        );
    }
    if !ios_staticlib_matches_required_platform(&layout.flutter_ios_staticlib)? {
        let expected = expected_ios_platform()
            .map(|platform| platform.label())
            .unwrap_or("the current iOS SDK");
        bail!(
            "Rust iOS staticlib was built for a different Apple platform than {expected}; rebuild with `cargo xtask build {}`: {}",
            suggested_ios_build_mode(),
            layout.flutter_ios_staticlib.display()
        );
    }
    Ok(())
}

pub(super) fn sync_ios_staticlib_for_current_sdk(layout: &ArtifactLayout) -> Result<()> {
    if is_ios_device_sdk() {
        build_ios_staticlib(layout, IosTarget::DeviceArm64)
    } else {
        let arches = expected_ios_arches();
        let build_arm64 = arches.is_empty() || arches.contains(&"arm64");
        let build_x86_64 = arches.is_empty() || arches.contains(&"x86_64");

        if build_arm64 {
            build_ios_staticlib(layout, IosTarget::SimulatorArm64)?;
        }
        if build_x86_64 {
            build_ios_staticlib(layout, IosTarget::SimulatorX86_64)?;
        }

        match (build_arm64, build_x86_64) {
            (true, true) => create_ios_universal_staticlib(layout),
            (true, false) => Ok(()),
            (false, true) => copy_file(
                &ios_staticlib_artifact(layout, IosTarget::SimulatorX86_64),
                &layout.flutter_ios_staticlib,
            ),
            (false, false) => {
                bail!("unable to determine iOS simulator architecture from Xcode environment")
            }
        }
    }
}

pub(super) fn ios_staticlib_matches_current_sdk(path: &Path) -> Result<bool> {
    Ok(ios_staticlib_has_required_arches(path)? && ios_staticlib_matches_required_platform(path)?)
}

pub(super) fn ios_staticlib_has_required_arches(path: &Path) -> Result<bool> {
    let arches = expected_ios_arches();
    if arches.is_empty()
        || !path.is_file()
        || !cfg!(target_os = "macos")
        || !command_available("lipo")
    {
        return Ok(true);
    }
    let mut command = Command::new("lipo");
    command.arg(path).arg("-verify_arch").args(&arches);
    let status = command.status().with_context(|| {
        format!(
            "failed to verify iOS staticlib arches for {}",
            path.display()
        )
    })?;
    Ok(status.success())
}

pub(super) fn ios_staticlib_matches_required_platform(path: &Path) -> Result<bool> {
    let Some(expected) = expected_ios_platform() else {
        return Ok(true);
    };
    if !path.is_file() || !cfg!(target_os = "macos") || !command_available("otool") {
        return Ok(true);
    }
    let output = Command::new("otool")
        .arg("-l")
        .arg(path)
        .output()
        .with_context(|| {
            format!(
                "failed to inspect iOS staticlib platform for {}",
                path.display()
            )
        })?;
    if !output.status.success() {
        bail!("otool -l {} exited with {}", path.display(), output.status);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(ios_otool_output_matches_platform(&stdout, expected))
}

pub(super) fn expected_ios_arches() -> Vec<&'static str> {
    let env_arches = expected_ios_arches_from_env();
    if !env_arches.is_empty() {
        return env_arches;
    }
    if is_ios_device_sdk() {
        return vec!["arm64"];
    }
    if is_ios_simulator_sdk() {
        return vec!["arm64", "x86_64"];
    }
    match env::var("CURRENT_ARCH").ok().as_deref() {
        Some("arm64") => vec!["arm64"],
        Some("x86_64") => vec!["x86_64"],
        _ => Vec::new(),
    }
}

pub(super) fn expected_ios_arches_from_env() -> Vec<&'static str> {
    for key in ["ARCHS", "CURRENT_ARCH"] {
        if let Ok(value) = env::var(key) {
            let arches = parse_ios_arch_tokens(&value);
            if !arches.is_empty() {
                return arches;
            }
        }
    }
    Vec::new()
}

pub(super) fn parse_ios_arch_tokens(value: &str) -> Vec<&'static str> {
    let mut arches = Vec::new();
    for token in value.split(|ch: char| ch.is_whitespace() || ch == ',') {
        let arch = match token {
            "arm64" => "arm64",
            "x86_64" => "x86_64",
            _ => continue,
        };
        if !arches.contains(&arch) {
            arches.push(arch);
        }
    }
    arches
}

pub(super) fn suggested_ios_build_mode() -> &'static str {
    if is_ios_device_sdk() {
        "ios-device"
    } else {
        "ios-universal"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IosSdkPlatform {
    Device,
    Simulator,
}

impl IosSdkPlatform {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Device => "iOS",
            Self::Simulator => "iOS simulator",
        }
    }

    pub(super) fn mach_o_platform_code(self) -> &'static str {
        match self {
            Self::Device => "2",
            Self::Simulator => "7",
        }
    }
}

pub(super) fn expected_ios_platform() -> Option<IosSdkPlatform> {
    if is_ios_device_sdk() {
        Some(IosSdkPlatform::Device)
    } else if is_ios_simulator_sdk() {
        Some(IosSdkPlatform::Simulator)
    } else {
        None
    }
}

pub(super) fn ios_otool_output_matches_platform(output: &str, expected: IosSdkPlatform) -> bool {
    let mut saw_platform = false;
    for line in output.lines().map(str::trim) {
        if let Some(platform) = line.strip_prefix("platform ") {
            saw_platform = true;
            if platform.split_whitespace().next() != Some(expected.mach_o_platform_code()) {
                return false;
            }
            continue;
        }
        if line == "cmd LC_VERSION_MIN_IPHONEOS" {
            saw_platform = true;
            if expected != IosSdkPlatform::Device {
                return false;
            }
            continue;
        }
        if line == "cmd LC_VERSION_MIN_IPHONESIMULATOR" {
            saw_platform = true;
            if expected != IosSdkPlatform::Simulator {
                return false;
            }
        }
    }
    saw_platform
}

pub(super) fn is_ios_device_sdk() -> bool {
    xcode_platform_hint().is_some_and(|value| value.contains("iphoneos"))
}

pub(super) fn is_ios_simulator_sdk() -> bool {
    xcode_platform_hint()
        .is_some_and(|value| value.contains("iphonesimulator") || value.contains("simulator"))
}

pub(super) fn xcode_platform_hint() -> Option<String> {
    [
        "SDK_NAME",
        "EFFECTIVE_PLATFORM_NAME",
        "PLATFORM_NAME",
        "SDKROOT",
    ]
    .iter()
    .find_map(|key| env::var(key).ok())
    .map(|value| value.to_ascii_lowercase())
}
