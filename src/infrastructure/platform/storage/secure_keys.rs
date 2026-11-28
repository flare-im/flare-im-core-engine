//! Volatile secure-key provider and platform key provisioning.
use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use rand::RngCore;
use tokio::sync::RwLock;

pub use crate::domain::transaction::{
    LOCAL_DATABASE_KEY_BYTES, SecureKeyDescriptor, SecureKeyStore, SecureSecret,
    validate_local_database_key,
};
use crate::error::Result;

/// Volatile implementation for tests and host integration scaffolding.
///
/// This is not a production secure store; dropping the value loses every key.
#[derive(Default)]
pub struct VolatileSecureKeyStore {
    secrets: RwLock<HashMap<String, SecureSecret>>,
}

impl VolatileSecureKeyStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shared() -> Arc<Self> {
        Arc::new(Self::new())
    }
}

#[async_trait]
impl SecureKeyStore for VolatileSecureKeyStore {
    async fn get_secret(&self, descriptor: &SecureKeyDescriptor) -> Result<Option<SecureSecret>> {
        Ok(self
            .secrets
            .read()
            .await
            .get(&descriptor.storage_key())
            .cloned())
    }

    async fn put_secret(
        &self,
        descriptor: &SecureKeyDescriptor,
        secret: SecureSecret,
    ) -> Result<()> {
        self.secrets
            .write()
            .await
            .insert(descriptor.storage_key(), secret);
        Ok(())
    }

    async fn delete_secret(&self, descriptor: &SecureKeyDescriptor) -> Result<()> {
        self.secrets.write().await.remove(&descriptor.storage_key());
        Ok(())
    }
}

/// Loads the local DB key from the platform store, generating and storing a
/// fresh random key on first use.
pub async fn load_or_create_local_database_key(
    key_store: &dyn SecureKeyStore,
    descriptor: &SecureKeyDescriptor,
) -> Result<SecureSecret> {
    if let Some(secret) = key_store.get_secret(descriptor).await? {
        validate_local_database_key(&secret)?;
        return Ok(secret);
    }

    let mut key = vec![0_u8; LOCAL_DATABASE_KEY_BYTES];
    rand::thread_rng().fill_bytes(&mut key);
    let secret = SecureSecret::new(key)?;
    key_store.put_secret(descriptor, secret.clone()).await?;
    Ok(secret)
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/storage/secure_keys/tests.rs"]
mod tests;
