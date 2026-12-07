use super::*;
use crate::extension::capability::{
    SdkPluginManifest, SdkPluginOperationManifest, SdkPluginPermissionManifest,
};
use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::RwLock;

struct CountingPlugin {
    invoke_calls: Arc<AtomicUsize>,
}

#[async_trait]
impl SdkCapabilityPlugin for CountingPlugin {
    fn plugin_id(&self) -> &'static str {
        "test.plugin"
    }

    fn capability_namespaces(&self) -> &'static [&'static str] {
        &["test"]
    }

    fn manifest(&self) -> SdkPluginManifest {
        let mut manifest =
            SdkPluginManifest::builtin(self.plugin_id(), self.capability_namespaces());
        manifest.operations = vec![SdkPluginOperationManifest::new("test.echo")];
        manifest
    }

    async fn invoke(
        &self,
        capability_id: &str,
        _payload: Value,
        _conversation_id: Option<&str>,
        _app_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.invoke_calls.fetch_add(1, Ordering::SeqCst);
        Ok(CapabilityDispatchResult {
            request_id: String::new(),
            success: true,
            plugin_id: self.plugin_id().to_string(),
            capability_id: capability_id.to_string(),
            data: Value::Null,
            error: None,
        })
    }
}

struct ManifestPlugin {
    manifest: SdkPluginManifest,
    invoke_calls: Arc<AtomicUsize>,
}

#[async_trait]
impl SdkCapabilityPlugin for ManifestPlugin {
    fn plugin_id(&self) -> &'static str {
        "manifest.plugin"
    }

    fn capability_namespaces(&self) -> &'static [&'static str] {
        &["manifest"]
    }

    fn manifest(&self) -> SdkPluginManifest {
        self.manifest.clone()
    }

    async fn invoke(
        &self,
        capability_id: &str,
        _payload: Value,
        _conversation_id: Option<&str>,
        _app_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.invoke_calls.fetch_add(1, Ordering::SeqCst);
        Ok(CapabilityDispatchResult {
            request_id: String::new(),
            success: true,
            plugin_id: self.plugin_id().to_string(),
            capability_id: capability_id.to_string(),
            data: Value::Null,
            error: None,
        })
    }
}

#[tokio::test]
async fn session_bound_registry_rejects_plugin_invocation_after_logout() {
    let current_user_id = Arc::new(RwLock::new("alice".to_string()));
    let guard = crate::runtime::session::guard::SessionGuard::new(
        current_user_id.clone(),
        "capability registry",
    );
    let registry = SdkCapabilityRegistry::new().for_session(Arc::new(guard));
    let invoke_calls = Arc::new(AtomicUsize::new(0));
    registry
        .register(Arc::new(CountingPlugin {
            invoke_calls: invoke_calls.clone(),
        }))
        .expect("register test plugin");

    *current_user_id.write().await = String::new();

    let err = registry
        .invoke("test.echo", Value::Null, None, None)
        .await
        .expect_err("logged-out registry invoke must fail");
    assert_eq!(err.code(), Some(ErrorCode::NotConnected));
    assert_eq!(invoke_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn registry_disable_blocks_plugin_invocation() {
    let registry = SdkCapabilityRegistry::new();
    let invoke_calls = Arc::new(AtomicUsize::new(0));
    registry
        .register(Arc::new(CountingPlugin {
            invoke_calls: invoke_calls.clone(),
        }))
        .expect("register test plugin");

    registry.disable("test.plugin").expect("disable plugin");
    assert!(!registry.is_enabled("test.plugin"));

    let err = registry
        .invoke("test.echo", Value::Null, None, None)
        .await
        .expect_err("disabled plugin must reject invoke");
    assert_eq!(err.code(), Some(ErrorCode::OperationNotSupported));
    assert_eq!(invoke_calls.load(Ordering::SeqCst), 0);

    registry.enable("test.plugin").expect("enable plugin");
    registry
        .invoke("test.echo", Value::Null, None, None)
        .await
        .expect("enabled plugin accepts invoke");
    assert_eq!(invoke_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn register_rejects_manifest_namespace_mismatch() {
    let registry = SdkCapabilityRegistry::new();
    let mut manifest = SdkPluginManifest::builtin("manifest.plugin", &["other"]);
    manifest.display_name = "Mismatch".to_string();

    let err = registry
        .register(Arc::new(ManifestPlugin {
            manifest,
            invoke_calls: Arc::new(AtomicUsize::new(0)),
        }))
        .expect_err("namespace mismatch must reject registration");
    assert_eq!(err.code(), Some(ErrorCode::ConfigurationError));
}

#[test]
fn empty_operations_do_not_grant_the_entire_namespace() {
    let registry = SdkCapabilityRegistry::new();
    let manifest = SdkPluginManifest::builtin("manifest.plugin", &["manifest"]);
    assert!(!manifest.owns_capability("manifest.anything"));
    assert!(
        registry
            .register(Arc::new(ManifestPlugin {
                manifest,
                invoke_calls: Arc::new(AtomicUsize::new(0)),
            }))
            .is_err()
    );
    assert!(
        registry
            .resolve_by_capability("manifest.anything")
            .is_none()
    );
}

#[test]
fn register_accepts_min_sdk_version_of_registered_plugins() {
    // 已登记的插件 manifest 写 1.2.0；包版本统一回 1.0.0 后它们仍要能注册。
    let registry = SdkCapabilityRegistry::new();
    let mut manifest = SdkPluginManifest::builtin("manifest.plugin", &["manifest"]);
    manifest.operations = vec![SdkPluginOperationManifest::new("manifest.echo")];
    manifest.min_sdk_version = Some("1.2.0".to_string());

    registry
        .register(Arc::new(ManifestPlugin {
            manifest,
            invoke_calls: Arc::new(AtomicUsize::new(0)),
        }))
        .expect("plugins targeting the current plugin SDK version must register");
}

#[test]
fn register_rejects_incompatible_min_sdk_version() {
    let registry = SdkCapabilityRegistry::new();
    let mut manifest = SdkPluginManifest::builtin("manifest.plugin", &["manifest"]);
    manifest.operations = vec![SdkPluginOperationManifest::new("manifest.echo")];
    manifest.min_sdk_version = Some("999.0.0".to_string());

    let err = registry
        .register(Arc::new(ManifestPlugin {
            manifest,
            invoke_calls: Arc::new(AtomicUsize::new(0)),
        }))
        .expect_err("future min sdk version must reject registration");
    assert_eq!(err.code(), Some(ErrorCode::ConfigurationError));
    assert!(
        err.to_string().contains("incompatible_min_sdk_version"),
        "rejected for another reason: {err}"
    );
}

#[tokio::test]
async fn manifest_operations_gate_dispatch() {
    let registry = SdkCapabilityRegistry::new();
    let mut manifest = SdkPluginManifest::builtin("manifest.plugin", &["manifest"]);
    manifest.permissions = vec![SdkPluginPermissionManifest {
        id: "call".to_string(),
        description: "Allows call dispatch.".to_string(),
    }];
    let mut operation = SdkPluginOperationManifest::new("echo");
    operation.permissions = vec!["call".to_string()];
    manifest.operations = vec![operation];
    let invoke_calls = Arc::new(AtomicUsize::new(0));
    registry
        .register(Arc::new(ManifestPlugin {
            manifest,
            invoke_calls: invoke_calls.clone(),
        }))
        .expect("register manifest plugin");

    registry
        .invoke("manifest.echo", Value::Null, None, None)
        .await
        .expect("declared operation accepts invoke");
    let err = registry
        .invoke("manifest.other", Value::Null, None, None)
        .await
        .expect_err("undeclared operation rejects invoke");
    assert_eq!(err.code(), Some(ErrorCode::OperationNotSupported));
    assert_eq!(invoke_calls.load(Ordering::SeqCst), 1);
}
