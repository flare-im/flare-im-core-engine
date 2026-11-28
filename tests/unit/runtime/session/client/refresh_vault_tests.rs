use super::*;
use crate::infrastructure::platform::storage::secure_keys::VolatileSecureKeyStore;

/// 按用户分开存，覆盖写，删了就没有；与加密本地库的密钥不是同一项。
#[tokio::test]
async fn refresh_tokens_are_kept_per_user() {
    let store = Arc::new(VolatileSecureKeyStore::new());
    let vault = RefreshTokenVault::new(store.clone(), "flare-im-core-sdk", "0");
    assert_eq!(vault.load("alice").await, None);

    vault.save("alice", "r1").await;
    vault.save("alice", "r2").await;
    vault.save("bob", "b1").await;
    assert_eq!(vault.load("alice").await.as_deref(), Some("r2"));
    assert_eq!(vault.load("bob").await.as_deref(), Some("b1"));
    let database_key = SecureKeyDescriptor::local_database("flare-im-core-sdk", "0", "alice");
    assert!(store.get_secret(&database_key).await.unwrap().is_none());

    vault.clear("alice").await;
    assert_eq!(vault.load("alice").await, None);
    assert_eq!(vault.load("bob").await.as_deref(), Some("b1"));
    let other_tenant = RefreshTokenVault::new(store, "flare-im-core-sdk", "t2");
    assert_eq!(other_tenant.load("bob").await, None, "租户也分开");
}
