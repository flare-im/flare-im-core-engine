use super::super::secure_key_fixture::VolatileSecureKeyStore;
use super::*;
use flare_im_core_engine::ErrorCode;

#[tokio::test]
async fn local_database_key_is_generated_once_and_reused() {
    let store = VolatileSecureKeyStore::new();
    let descriptor = SecureKeyDescriptor::local_database("flare", "tenant-a", "alice");

    let first = load_or_create_local_database_key(&store, &descriptor)
        .await
        .expect("first key");
    let second = load_or_create_local_database_key(&store, &descriptor)
        .await
        .expect("second key");

    assert_eq!(first.expose_secret().len(), LOCAL_DATABASE_KEY_BYTES);
    assert_eq!(first, second);
}

#[tokio::test]
async fn invalid_stored_database_key_is_rejected() {
    let store = VolatileSecureKeyStore::new();
    let descriptor = SecureKeyDescriptor::local_database("flare", "tenant-a", "alice");
    store
        .put_secret(&descriptor, SecureSecret::new(vec![1, 2, 3]).unwrap())
        .await
        .expect("store key");

    let err = load_or_create_local_database_key(&store, &descriptor)
        .await
        .expect_err("invalid stored key");

    assert_eq!(err.code(), Some(ErrorCode::ConfigurationError));
}

#[test]
fn secure_secret_debug_redacts_material() {
    let secret = SecureSecret::new(vec![7; LOCAL_DATABASE_KEY_BYTES]).unwrap();
    let debug = format!("{secret:?}");

    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains("7, 7, 7"));
}

#[test]
fn descriptor_storage_key_is_platform_safe() {
    let descriptor = SecureKeyDescriptor::new("flare im", "tenant/a", "user:b", "local db");

    assert_eq!(
        descriptor.storage_key(),
        "flare_im:tenant_a:user_b:local_db"
    );
}
