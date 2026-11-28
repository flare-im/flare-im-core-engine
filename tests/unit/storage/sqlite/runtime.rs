use super::*;
use flare_im_core_engine::prelude::StorageEncryptionConfig;

fn encrypted_sqlite_config() -> StorageConfig {
    StorageConfig {
        kind: StorageKind::Sqlite,
        namespace: "flare".to_string(),
        tenant_id: "0".to_string(),
        user_id: "alice".to_string(),
        path: Some(
            std::env::temp_dir()
                .join("flare-im-encrypted-sqlite-unused")
                .to_string_lossy()
                .into_owned(),
        ),
        encryption: StorageEncryptionConfig::required(),
    }
}

#[tokio::test]
async fn encrypted_sqlite_open_requires_secure_key_store() {
    let err = match open_store_from_config(&encrypted_sqlite_config(), None).await {
        Ok(_) => panic!("missing secure key store must fail"),
        Err(err) => err,
    };
    assert_eq!(err.code(), Some(ErrorCode::ConfigurationError));
}

#[test]
fn only_the_plain_account_database_can_be_shared_by_plain_sqlite_consumers() {
    use super::super::secure_key_fixture::VolatileSecureKeyStore;
    use super::super::{SqliteAccountStore, encrypted_sqlite, sqlite};
    use flare_im_core_engine::client::LoginDbKind;
    assert!(SqliteAccountStore::is_plain_sqlite(&sqlite()));
    let encrypted = encrypted_sqlite(Arc::new(VolatileSecureKeyStore::new()), Default::default());
    assert!(!SqliteAccountStore::is_plain_sqlite(&encrypted));
    assert!(!SqliteAccountStore::is_plain_sqlite(
        &LoginDbKind::provided(in_memory_im_provider())
    ));
}

#[tokio::test]
async fn encryption_key_namespace_is_independent_of_data_partition_and_reuses_the_key() {
    use super::super::{
        secure_key_fixture::VolatileSecureKeyStore, secure_keys::load_or_create_local_database_key,
    };
    use flare_im_core_engine::storage::SecureKeyDescriptor;
    for key_namespace in [None, Some("configured-vault")] {
        let root =
            std::env::temp_dir().join(format!("flare-key-namespace-{}", uuid::Uuid::new_v4()));
        let mut config = encrypted_sqlite_config();
        config.path = Some(root.to_string_lossy().into());
        config.namespace = "data-scope".into();
        config.encryption.key_namespace = key_namespace.map(str::to_owned);
        config.encryption.key_name = Some("named-key".into());
        let keys = Arc::new(VolatileSecureKeyStore::new());
        let descriptor = SecureKeyDescriptor::new(
            key_namespace.unwrap_or("data-scope"),
            "0",
            "alice",
            "named-key",
        );
        let original = load_or_create_local_database_key(keys.as_ref(), &descriptor)
            .await
            .unwrap();
        let opened = open_store_from_config(&config, Some(keys.clone())).await;
        let actual = keys.get_secret(&descriptor).await.unwrap().unwrap();
        assert_eq!(actual.expose_secret(), original.expose_secret());
        let data_path =
            super::super::provider::resolve_user_db_path(&root, "data-scope", "0", "alice");
        assert!(data_path.parent().unwrap().is_dir());
        if key_namespace.is_some() {
            assert!(
                keys.get_secret(&SecureKeyDescriptor::new(
                    "data-scope",
                    "0",
                    "alice",
                    "named-key"
                ))
                .await
                .unwrap()
                .is_none()
            );
            assert!(
                !super::super::provider::resolve_user_db_path(
                    &root,
                    "configured-vault",
                    "0",
                    "alice"
                )
                .parent()
                .unwrap()
                .exists()
            );
        }
        drop(opened);
        tokio::fs::remove_dir_all(root).await.unwrap();
    }
}

#[test]
fn index_maintenance_also_runs_on_a_thread_without_a_tokio_context() {
    let (sender, receiver) = std::sync::mpsc::channel();
    spawn_background(async move {
        sender.send(()).unwrap();
    });
    receiver
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
}
