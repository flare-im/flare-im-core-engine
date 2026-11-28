use std::collections::HashMap;

use async_trait::async_trait;
use tokio::sync::RwLock;

use flare_im_core_engine::Result;
use flare_im_core_engine::storage::{SecureKeyDescriptor, SecureKeyStore, SecureSecret};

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
