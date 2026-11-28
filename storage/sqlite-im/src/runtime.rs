//! Storage adapter factory.

use std::sync::Arc;

/// Start index maintenance on the host runtime when available. Native hosts
/// can also submit database work from a synchronous bridge thread.
pub(super) fn spawn_background(task: impl std::future::Future<Output = ()> + Send + 'static) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        std::mem::drop(handle.spawn(task));
        return;
    }

    static INDEX_RUNTIME: std::sync::OnceLock<Option<tokio::runtime::Runtime>> =
        std::sync::OnceLock::new();
    let fallback = INDEX_RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("flare-sqlite-index")
            .enable_all()
            .build()
            .map_err(|error| tracing::warn!(%error, "start index maintenance runtime"))
            .ok()
    });
    if let Some(runtime) = fallback {
        std::mem::drop(runtime.spawn(task));
    }
}

use flare_im_core_engine::prelude::{StorageConfig, StorageKind};
use flare_im_core_engine::storage::SecureKeyStore;
use flare_im_core_engine::storage::StoreProvider;
use flare_im_core_engine::storage::in_memory_im_provider;
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};

pub(super) async fn open_store_from_config(
    config: &StorageConfig,
    secure_key_store: Option<Arc<dyn SecureKeyStore>>,
) -> Result<StoreProvider> {
    match config.kind {
        StorageKind::Memory => Ok(in_memory_im_provider()),
        StorageKind::Sqlite => open_sqlite_stores(config, secure_key_store).await,
        StorageKind::IndexedDb => Err(CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            "IndexedDB storage must be injected by the Web storage adapter",
        )),
        StorageKind::Custom => Err(CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            "custom storage requires an injected StoreProvider",
        )),
    }
}

async fn open_sqlite_stores(
    config: &StorageConfig,
    secure_key_store: Option<Arc<dyn SecureKeyStore>>,
) -> Result<StoreProvider> {
    use super::provider::sqlite_security_config_from_secure_key_store;
    use flare_im_core_engine::storage::SecureKeyDescriptor;
    use std::path::PathBuf;

    use super::provider::{open_sqlite_store_for_user, open_sqlite_store_for_user_with_security};
    use flare_im_core_engine::client::lifecycle::default_sdk_data_root;

    let user_id = config.user_id.trim();
    if user_id.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            "SQLite storage requires storage.user_id",
        ));
    }
    let base_data_dir = config
        .path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(default_sdk_data_root);
    if config.encryption.is_enabled() {
        let secure_key_store = secure_key_store.ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "SQLite encryption requires a SecureKeyStore",
            )
        })?;
        let descriptor = SecureKeyDescriptor::new(
            config
                .encryption
                .key_namespace
                .as_deref()
                .unwrap_or(&config.namespace),
            &config.tenant_id,
            user_id,
            config
                .encryption
                .key_name
                .as_deref()
                .unwrap_or("local_database.v1"),
        );
        let security =
            sqlite_security_config_from_secure_key_store(secure_key_store.as_ref(), &descriptor)
                .await?;
        return open_sqlite_store_for_user_with_security(
            &base_data_dir,
            &config.namespace,
            &config.tenant_id,
            user_id,
            security,
        )
        .await;
    }
    open_sqlite_store_for_user(
        &base_data_dir,
        &config.namespace,
        &config.tenant_id,
        user_id,
    )
    .await
}

#[cfg(test)]
#[path = "../../../tests/unit/storage/sqlite/runtime.rs"]
mod tests;
