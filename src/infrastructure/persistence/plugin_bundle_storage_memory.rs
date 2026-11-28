//! Bundle storage kept for the life of the process: the store of a client
//! without a user database (the browser), and of tests.
use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use serde_json::Value;

use crate::Result;
use crate::extension::capability::port::{
    PluginBundleStorage, PluginBundleStorageScope, bundle_storage_cost, bundle_storage_error,
    bundle_storage_fits, bundle_storage_quota_exceeded, valid_bundle_storage_key,
};

type Namespace = (String, String, String);

#[derive(Default)]
pub struct MemoryPluginBundleStorage {
    values: Mutex<BTreeMap<Namespace, BTreeMap<String, Value>>>,
}

impl MemoryPluginBundleStorage {
    pub fn new() -> Self {
        Self::default()
    }

    fn namespace(scope: &PluginBundleStorageScope) -> Namespace {
        (
            scope.tenant_id.clone(),
            scope.user_id.clone(),
            scope.plugin_id.clone(),
        )
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, BTreeMap<Namespace, BTreeMap<String, Value>>> {
        self.values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn checked(scope: &PluginBundleStorageScope, key: &str) -> Result<()> {
    scope.validate()?;
    if !valid_bundle_storage_key(key) {
        return Err(bundle_storage_error("invalid_key"));
    }
    Ok(())
}

#[async_trait]
impl PluginBundleStorage for MemoryPluginBundleStorage {
    async fn get(&self, scope: &PluginBundleStorageScope, key: &str) -> Result<Option<Value>> {
        checked(scope, key)?;
        Ok(self
            .locked()
            .get(&Self::namespace(scope))
            .and_then(|values| values.get(key).cloned()))
    }

    async fn set(&self, scope: &PluginBundleStorageScope, key: &str, value: &Value) -> Result<()> {
        checked(scope, key)?;
        let cost = bundle_storage_cost(key, value)?;
        let mut all = self.locked();
        let values = all.entry(Self::namespace(scope)).or_default();
        let mut used = 0;
        let mut replaced = 0;
        for (k, v) in values.iter() {
            let c = bundle_storage_cost(k, v)?;
            used += c;
            if k == key {
                replaced = c;
            }
        }
        if !bundle_storage_fits(used, replaced, cost) {
            return Err(bundle_storage_quota_exceeded());
        }
        values.insert(key.to_owned(), value.clone());
        Ok(())
    }

    async fn remove(&self, scope: &PluginBundleStorageScope, key: &str) -> Result<bool> {
        checked(scope, key)?;
        Ok(self
            .locked()
            .get_mut(&Self::namespace(scope))
            .is_some_and(|values| values.remove(key).is_some()))
    }

    async fn keys(
        &self,
        scope: &PluginBundleStorageScope,
        prefix: Option<&str>,
    ) -> Result<Vec<String>> {
        scope.validate()?;
        Ok(self
            .locked()
            .get(&Self::namespace(scope))
            .map(|values| {
                values
                    .keys()
                    .filter(|k| prefix.is_none_or(|p| k.starts_with(p)))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn clear_user(&self, tenant_id: &str, user_id: &str) -> Result<u64> {
        let mut all = self.locked();
        let before = all.len();
        all.retain(|(tenant, user, _), _| tenant != tenant_id || user != user_id);
        Ok((before - all.len()) as u64)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/infrastructure/persistence/plugin_bundle_storage_memory/tests.rs"]
mod tests;
