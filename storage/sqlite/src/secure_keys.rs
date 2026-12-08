//! Generate a database encryption key through the host credential store.

use rand::RngCore;

use flare_im_core_engine::Result;
use flare_im_core_engine::storage::{
    LOCAL_DATABASE_KEY_BYTES, SecureKeyDescriptor, SecureKeyStore, SecureSecret,
    validate_local_database_key,
};

/// Loads the local DB key from the platform store, generating and storing a
/// fresh random key on first use.
pub(super) async fn load_or_create_local_database_key(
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
#[path = "../../../tests/unit/storage/sqlite/secure_keys.rs"]
mod tests;
