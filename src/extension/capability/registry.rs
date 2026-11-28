//! [`SdkCapabilityRegistry`]：按 `capability_id` 前缀解析插件并派发。

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use serde_json::Value;

use crate::domain::session::port::SessionGeneration;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::CapabilityDispatchResult;
use crate::extension::capability::{SdkCapabilityPlugin, SdkPluginManifest};

struct RegisteredPlugin {
    plugin: Arc<dyn SdkCapabilityPlugin>,
    manifest: SdkPluginManifest,
    revoked: tokio::sync::watch::Sender<bool>,
}

#[derive(Default)]
struct Catalog {
    plugins: HashMap<String, RegisteredPlugin>,
    namespaces: HashMap<String, String>,
}

impl Catalog {
    fn owner(&self, capability: &str) -> Option<&str> {
        self.namespaces
            .iter()
            .find(|(ns, _)| {
                capability == ns.as_str()
                    || crate::domain::config::model::defaults::is_under_namespace(capability, ns)
            })
            .map(|(_, id)| id.as_str())
    }
}

#[derive(Clone)]
pub struct SdkCapabilityRegistry {
    generation: Option<Arc<dyn SessionGeneration>>,
    catalog: Arc<RwLock<Catalog>>,
}

impl SdkCapabilityRegistry {
    pub fn new() -> Self {
        Self {
            generation: None,
            catalog: Default::default(),
        }
    }
    pub(crate) fn for_session(mut self, generation: Arc<dyn SessionGeneration>) -> Self {
        self.generation = Some(generation);
        self
    }
    fn writable(&self) -> Result<std::sync::RwLockWriteGuard<'_, Catalog>> {
        let catalog = self.catalog.write().map_err(|_| registry_lock_failed())?;
        if let Some(guard) = self.generation.as_deref()
            && !guard.is_current()
        {
            return Err(guard.session_changed_error());
        }
        Ok(catalog)
    }

    pub fn register(&self, plugin: Arc<dyn SdkCapabilityPlugin>) -> Result<()> {
        let plugin_id = plugin.plugin_id().to_owned();
        let namespaces = plugin_namespaces(plugin.as_ref());
        let manifest = plugin.manifest();
        manifest.validate(&plugin_id, &namespaces)?;
        let mut catalog = self.writable()?;
        if catalog.plugins.contains_key(&plugin_id) {
            return Err(CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                format!("sdk.capability.plugin_already_registered:{plugin_id}"),
            ));
        }
        for ns in &namespaces {
            if catalog.namespaces.keys().any(|key| {
                key == ns
                    || crate::domain::config::model::defaults::is_under_namespace(key, ns)
                    || crate::domain::config::model::defaults::is_under_namespace(ns, key)
            }) {
                return Err(CoreSdkError::localized(
                    ErrorCode::OperationNotSupported,
                    format!("sdk.capability.namespace_already_registered:{ns}"),
                ));
            }
        }
        for ns in namespaces {
            catalog.namespaces.insert(ns, plugin_id.clone());
        }
        catalog.plugins.insert(
            plugin_id,
            RegisteredPlugin {
                plugin,
                manifest,
                revoked: tokio::sync::watch::channel(false).0,
            },
        );
        Ok(())
    }
    pub fn unregister(&self, plugin_id: &str) -> Result<()> {
        let mut catalog = self.writable()?;
        if let Some(entry) = catalog.plugins.remove(plugin_id) {
            entry.revoked.send_replace(true);
            catalog.namespaces.retain(|_, owner| owner != plugin_id);
        }
        Ok(())
    }
    pub fn enable(&self, plugin_id: &str) -> Result<()> {
        self.set_enabled(plugin_id, true)
    }
    pub fn disable(&self, plugin_id: &str) -> Result<()> {
        self.set_enabled(plugin_id, false)
    }
    pub fn is_enabled(&self, plugin_id: &str) -> bool {
        self.catalog
            .read()
            .ok()
            .and_then(|c| c.plugins.get(plugin_id).map(|e| !*e.revoked.borrow()))
            .unwrap_or(false)
    }
    pub fn manifest(&self, plugin_id: &str) -> Option<SdkPluginManifest> {
        self.catalog
            .read()
            .ok()?
            .plugins
            .get(plugin_id)
            .map(|entry| entry.manifest.clone())
    }
    pub fn list_manifests(&self) -> Vec<SdkPluginManifest> {
        self.catalog
            .read()
            .map(|catalog| {
                catalog
                    .plugins
                    .values()
                    .map(|e| e.manifest.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn get_plugin(&self, plugin_id: &str) -> Option<Arc<dyn SdkCapabilityPlugin>> {
        self.catalog
            .read()
            .ok()?
            .plugins
            .get(plugin_id)
            .map(|entry| entry.plugin.clone())
    }
    pub fn resolve_by_capability(
        &self,
        capability_id: &str,
    ) -> Option<Arc<dyn SdkCapabilityPlugin>> {
        let catalog = self.catalog.read().ok()?;
        catalog
            .plugins
            .get(catalog.owner(capability_id)?)
            .map(|entry| entry.plugin.clone())
    }
    pub async fn invoke(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        tenant_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        let invoke = async {
            let (plugin, mut revoked) = {
                let catalog = self.catalog.read().map_err(|_| registry_lock_failed())?;
                let owner = catalog.owner(capability_id).ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::OperationNotSupported,
                        format!("sdk.capability.no_plugin_for:{capability_id}"),
                    )
                })?;
                let entry = catalog
                    .plugins
                    .get(owner)
                    .ok_or_else(registry_lock_failed)?;
                if *entry.revoked.borrow() {
                    return Err(disabled(owner));
                }
                if !entry.manifest.owns_capability(capability_id) {
                    return Err(CoreSdkError::localized(
                        ErrorCode::OperationNotSupported,
                        format!("sdk.capability.operation_not_declared:{capability_id}"),
                    ));
                }
                (entry.plugin.clone(), entry.revoked.subscribe())
            };
            use futures::FutureExt;
            let work = std::panic::AssertUnwindSafe(plugin.invoke(
                capability_id,
                payload,
                conversation_id,
                tenant_id,
            ))
            .catch_unwind();
            let outcome = tokio::select! {
                biased;
                _ = revoked.wait_for(|v| *v) => None,
                result = work => Some(result),
            };
            match outcome {
                Some(result) if !*revoked.borrow() => result.map_err(|_| {
                    CoreSdkError::localized(ErrorCode::InternalError, "capability plugin panicked")
                })?,
                _ => Err(disabled(plugin.plugin_id())),
            }
        };
        let Some(guard) = self.generation.as_deref() else {
            return invoke.await;
        };
        let user = guard.capture_user().await?;
        tokio::select! {
            biased;
            _ = guard.wait_until_session_changes(user.as_deref().unwrap_or_default()) => {
                Err(guard.session_changed_error())
            }
            result = invoke => {
                guard.ensure_unchanged(user.as_deref()).await?;
                result
            }
        }
    }
    pub fn list_plugin_ids(&self) -> Vec<String> {
        self.catalog
            .read()
            .map(|c| c.plugins.keys().cloned().collect())
            .unwrap_or_default()
    }
    fn set_enabled(&self, plugin_id: &str, enabled: bool) -> Result<()> {
        let mut catalog = self.writable()?;
        let entry = catalog.plugins.get_mut(plugin_id).ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                format!("sdk.capability.plugin_not_registered:{plugin_id}"),
            )
        })?;
        if enabled && *entry.revoked.borrow() {
            entry.revoked = tokio::sync::watch::channel(false).0;
        } else if !enabled {
            entry.revoked.send_replace(true);
        }
        Ok(())
    }
}

fn disabled(plugin_id: &str) -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::OperationNotSupported,
        format!("sdk.capability.plugin_disabled:{plugin_id}"),
    )
}

impl Default for SdkCapabilityRegistry {
    fn default() -> Self {
        Self::new()
    }
}

fn plugin_namespaces(plugin: &dyn SdkCapabilityPlugin) -> Vec<String> {
    plugin
        .capability_namespaces()
        .iter()
        .map(|ns| (*ns).to_string())
        .collect()
}

fn registry_lock_failed() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::InternalError,
        "sdk.capability.registry_lock_failed",
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/extension/capability/registry/tests.rs"]
mod tests;
