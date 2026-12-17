use flare_im_core_engine::storage::{AccountStoreResources, OpenedAccountStore, StoreProvider};

use std::sync::{Arc, OnceLock};

use super::pool::{
    SqliteSecurityConfig, create_pool_with_security, database_url_from_path, open_pool,
    open_pool_with_security, register_schema_init_with, run_registered_schema_inits,
};

use super::account_resources::SqliteAccountResources;
use super::repos::{
    SqliteConversationParticipantRepo, SqliteConversationRepo, SqliteMediaCacheRepo,
    SqliteMessageRepo, SqlitePendingSendRepo, SqliteSyncCursorRepo, SqliteTimelineCoverageRepo,
    SqliteUploadManifestRepo, SqliteUserFileDownloadRepo, SqliteUserProfileRepo,
    init_schema as sqlite_init_schema,
};
use super::secure_keys::load_or_create_local_database_key;
use flare_im_core_engine::CoreSdkError;
use flare_im_core_engine::ErrorCode;
use flare_im_core_engine::Result;
use flare_im_core_engine::storage::local_storage_scope;
use flare_im_core_engine::storage::{
    MediaCacheAdmin, MediaCacheInvalidator, MediaCacheStore, UserFileDownloadStore,
};
use flare_im_core_engine::storage::{SecureKeyDescriptor, SecureKeyStore};
use std::path::PathBuf;

static CORE_SCHEMA: OnceLock<()> = OnceLock::new();

/// Unscoped legacy databases stay untouched: their app cannot be inferred safely.
pub fn resolve_user_db_path(
    base: &std::path::Path,
    namespace: &str,
    app_id: &str,
    user_id: &str,
) -> PathBuf {
    base.join("scopes")
        .join(local_storage_scope(namespace, app_id, user_id))
        .join("flare_im_core_sdk.db")
}

/// 与 SQLite 数据库文件**同目录**下的 `media_cache`（默认缓存根，与库文件并列）。
pub fn resolve_media_cache_dir_next_to_db(db_file: &std::path::Path) -> PathBuf {
    let parent = db_file
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    parent.join("media_cache")
}

/// 注册 IM 核心 SQLite 表结构（与业务层 schema 一并注册后，共享同一 `open_pool` 连接）。
pub fn ensure_core_sqlite_schema_registered() {
    CORE_SCHEMA.get_or_init(|| {
        register_schema_init_with("flare_im_core_schema", |pool| {
            let pool = pool.clone();
            async move {
                sqlite_init_schema(&pool)
                    .await
                    .map_err(|e| anyhow::anyhow!("{}", e))
            }
        });
    });
}

/// `sqlite:` 连接串，供 [`open_sqlite_store_provider`]。
#[inline]
pub fn sqlite_database_url_from_path(path: &std::path::Path) -> String {
    database_url_from_path(path)
}

/// 打开连接池并组装核心 SDK 所需的 SQLite 仓储集合。
///
/// `media_cache_dir`：媒体文件落盘根目录；为 `None` 时不启用本地媒体缓存（`resolve_media_access` 始终走网关）。
pub async fn open_sqlite_store_provider(
    database_url: &str,
    media_cache_dir: Option<&std::path::Path>,
) -> Result<StoreProvider> {
    open_sqlite_store_provider_with_security(
        database_url,
        media_cache_dir,
        SqliteSecurityConfig::default(),
    )
    .await
}

/// 打开连接池、应用 SQLite 安全配置并组装核心 SDK 所需的 SQLite 仓储集合。
pub async fn open_sqlite_store_provider_with_security(
    database_url: &str,
    media_cache_dir: Option<&std::path::Path>,
    security: SqliteSecurityConfig,
) -> Result<StoreProvider> {
    ensure_core_sqlite_schema_registered();
    let pool = if security.is_encryption_required() {
        open_pool_with_security(database_url, security).await
    } else {
        open_pool(database_url).await
    }
    .map_err(|e| {
        CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            format!("open_pool failed: {}", e),
        )
    })?;
    stores_from_pool(pool, media_cache_dir).await
}

async fn stores_from_pool(
    pool: sqlx::SqlitePool,
    media_cache_dir: Option<&std::path::Path>,
) -> Result<StoreProvider> {
    let conversations = Arc::new(SqliteConversationRepo::new(pool.clone()));
    conversations.repair_account_projections().await?;
    let pending_repo = Arc::new(SqlitePendingSendRepo::new(pool.clone()));
    let upload_manifest_repo = Arc::new(SqliteUploadManifestRepo::new(pool.clone()));
    let mut user_download_repo = SqliteUserFileDownloadRepo::new(pool.clone());
    if let Some(user_dir) = media_cache_dir.and_then(|dir| dir.parent()) {
        user_download_repo = user_download_repo.with_fallback_root(user_dir.join("downloads"));
    }
    let user_download_repo = Arc::new(user_download_repo);
    let user_repo = Arc::new(SqliteUserProfileRepo::new(pool.clone()));
    let (media_cache_store, media_cache_invalidation, media_cache_admin) = if let Some(root) =
        media_cache_dir
    {
        let repo = Arc::new(SqliteMediaCacheRepo::create(pool.clone(), root.to_path_buf()).await?);
        (
            Some(repo.clone() as Arc<dyn MediaCacheStore>),
            Some(repo.clone() as Arc<dyn MediaCacheInvalidator>),
            Some(repo as Arc<dyn MediaCacheAdmin>),
        )
    } else {
        (None, None, None)
    };
    Ok(StoreProvider {
        plugin_commands: Some(Arc::new(super::repos::SqlitePluginCommandRepo::new(
            pool.clone(),
        ))),
        plugin_consents: Some(Arc::new(super::repos::SqlitePluginConsentRepo::new(
            pool.clone(),
        ))),
        plugin_bundle_storage: Some(Arc::new(super::repos::SqlitePluginBundleStorageRepo::new(
            pool.clone(),
        ))),
        messages: Arc::new(SqliteMessageRepo::new(pool.clone())),
        conversations,
        conversation_participants: Some(Arc::new(SqliteConversationParticipantRepo::new(
            pool.clone(),
        ))),
        cursors: Arc::new(SqliteSyncCursorRepo::new(pool.clone())),
        timeline_coverage: Arc::new(SqliteTimelineCoverageRepo::new(pool.clone())),
        outgoing: Some(Arc::new(SqliteMessageRepo::new(pool.clone()))),
        pending_send_reader: Some(pending_repo.clone()),
        pending_send_writer: Some(pending_repo),
        upload_manifest_store: Some(upload_manifest_repo),
        media_cache_store,
        media_cache_invalidation,
        media_cache_admin,
        user_file_download_store: Some(user_download_repo as Arc<dyn UserFileDownloadStore>),
        user_profiles_reader: Some(user_repo.clone()),
        user_profiles_writer: Some(user_repo),
        extension_records: None,
    })
}

/// Builds SQLCipher security config from the platform secure key store.
pub async fn sqlite_security_config_from_secure_key_store(
    key_store: &dyn SecureKeyStore,
    descriptor: &SecureKeyDescriptor,
) -> Result<SqliteSecurityConfig> {
    let secret = load_or_create_local_database_key(key_store, descriptor).await?;
    Ok(SqliteSecurityConfig::new().with_encryption_key(hex::encode(secret.expose_secret())))
}

/// 在 `data_root` 下按用户目录打开库（路径规则见 [`resolve_user_db_path`]）。
/// The caller owns the storage lifecycle and must coordinate exclusive writes.
pub async fn open_sqlite_store_for_user(
    base_data_dir: &std::path::Path,
    namespace: &str,
    app_id: &str,
    user_id: &str,
) -> Result<StoreProvider> {
    open_sqlite_store_for_user_with_security(
        base_data_dir,
        namespace,
        app_id,
        user_id,
        SqliteSecurityConfig::default(),
    )
    .await
}

/// 在 `data_root` 下按用户目录打开加密 SQLite 库。
pub async fn open_sqlite_store_for_user_with_security(
    base_data_dir: &std::path::Path,
    namespace: &str,
    app_id: &str,
    user_id: &str,
    security: SqliteSecurityConfig,
) -> Result<StoreProvider> {
    let db_path = resolve_user_db_path(base_data_dir, namespace, app_id, user_id);
    open_account_pools(None, &db_path, security).await
}

pub(super) async fn open_account_store(
    base_data_dir: &std::path::Path,
    namespace: &str,
    app_id: &str,
    user_id: &str,
    security: impl Future<Output = Result<SqliteSecurityConfig>>,
) -> Result<OpenedAccountStore> {
    let path = resolve_user_db_path(base_data_dir, namespace, app_id, user_id);
    let (mut resources, db_path) = SqliteAccountResources::acquire(&path).await?;
    let security = security.await?;
    let stores = match open_account_pools(Some(&mut resources), &db_path, security).await {
        Ok(stores) => stores,
        Err(error) => {
            resources.close().await;
            return Err(error);
        }
    };
    Ok(OpenedAccountStore {
        stores,
        resources: Some(Box::new(resources)),
    })
}

async fn open_account_pools(
    mut resources: Option<&mut SqliteAccountResources>,
    db_path: &std::path::Path,
    security: SqliteSecurityConfig,
) -> Result<StoreProvider> {
    let cache_dir = resolve_media_cache_dir_next_to_db(db_path);
    tokio::fs::create_dir_all(&cache_dir).await.map_err(|e| {
        CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            format!(
                "media cache directory create_dir_all failed: path={}, error={}",
                cache_dir.display(),
                e
            ),
        )
    })?;
    tracing::info!(
        db = %db_path.display(),
        cache = %cache_dir.display(),
        encrypted = security.is_encryption_required(),
        "Opening SQLite store"
    );
    let database_url = sqlite_database_url_from_path(db_path);
    let records_url =
        sqlite_database_url_from_path(&db_path.with_file_name("extension_records.db"));
    let mut stores = if let Some(resources) = resources.as_deref_mut() {
        ensure_core_sqlite_schema_registered();
        let pool = create_pool_with_security(&database_url, security.clone())
            .await
            .map_err(|e| {
                CoreSdkError::localized(
                    ErrorCode::ConfigurationError,
                    format!("open_pool failed: {e}"),
                )
            })?;
        resources.retain_pool(&pool);
        run_registered_schema_inits(&pool).await.map_err(|e| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                format!("SQLite schema init failed: {e}"),
            )
        })?;
        stores_from_pool(pool, Some(&cache_dir)).await?
    } else {
        open_sqlite_store_provider_with_security(&database_url, Some(&cache_dir), security.clone())
            .await?
    };
    let records = create_pool_with_security(&records_url, security)
        .await
        .map_err(|e| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                format!("extension records pool failed: {e}"),
            )
        })?;
    if let Some(resources) = resources {
        resources.retain_pool(&records);
    }
    stores.extension_records = Some(Arc::new(
        super::extension_records::SqliteExtensionRecords::open(records).await?,
    ));
    Ok(stores)
}

/// 在 `data_root` 下按用户目录打开加密 SQLite 库，并从平台 `SecureKeyStore` 首启生成/后续复用 DB key。
pub async fn open_sqlite_store_for_user_with_secure_key_store(
    base_data_dir: &std::path::Path,
    user_id: &str,
    key_namespace: &str,
    app_id: &str,
    key_name: Option<&str>,
    key_store: &dyn SecureKeyStore,
) -> Result<StoreProvider> {
    let descriptor = SecureKeyDescriptor::new(
        key_namespace,
        app_id,
        user_id,
        key_name.unwrap_or("local_database.v1"),
    );
    let security = sqlite_security_config_from_secure_key_store(key_store, &descriptor).await?;
    open_sqlite_store_for_user_with_security(
        base_data_dir,
        key_namespace,
        app_id,
        user_id,
        security,
    )
    .await
}

pub(super) async fn open_account_store_with_secure_key_store(
    base_data_dir: &std::path::Path,
    user_id: &str,
    key_namespace: &str,
    app_id: &str,
    key_name: Option<&str>,
    key_store: &dyn SecureKeyStore,
) -> Result<OpenedAccountStore> {
    let descriptor = SecureKeyDescriptor::new(
        key_namespace,
        app_id,
        user_id,
        key_name.unwrap_or("local_database.v1"),
    );
    open_account_store(
        base_data_dir,
        key_namespace,
        app_id,
        user_id,
        sqlite_security_config_from_secure_key_store(key_store, &descriptor),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::super::secure_key_fixture::VolatileSecureKeyStore;
    use super::*;
    use flare_im_core_engine::storage::LOCAL_DATABASE_KEY_BYTES;

    #[tokio::test]
    async fn open_sqlite_store_for_user_supports_data_root_with_spaces() {
        let root =
            std::env::temp_dir().join(format!("flare im sdk data root {}", std::process::id()));
        {
            let _stores = open_sqlite_store_for_user(&root, "flare-im-core-sdk", "0", "hugo")
                .await
                .expect("open store");
        }

        assert!(resolve_user_db_path(&root, "flare-im-core-sdk", "0", "hugo").exists());
        let _ = tokio::fs::remove_dir_all(root).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn account_writer_uses_the_same_lock_through_a_storage_root_alias() {
        let root = std::env::temp_dir().join(format!("flare-writer-{}", uuid::Uuid::new_v4()));
        let real = root.join("real");
        let alias = root.join("alias");
        tokio::fs::create_dir_all(&real).await.unwrap();
        tokio::fs::symlink(&real, &alias).await.unwrap();
        let open = |path: PathBuf| async move {
            open_account_store(&path, "test", "app", "user", async {
                Ok(Default::default())
            })
            .await
        };

        let owner = open(real).await.unwrap();
        let contender = open(alias.clone()).await.err().expect("conflicting writer");
        assert_eq!(contender.code(), Some(ErrorCode::LocalStoreInUse));
        assert!(!contender.is_retryable());

        owner.resources.unwrap().close().await;
        let stale_read = owner.stores.messages.get("stale").await.unwrap_err();
        assert_eq!(stale_read.code(), Some(ErrorCode::DatabaseError));
        let successor = open(alias).await.unwrap();
        assert!(
            successor
                .stores
                .messages
                .get("missing")
                .await
                .unwrap()
                .is_none()
        );
        successor.resources.unwrap().close().await;
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn failed_extension_pool_open_releases_the_account_writer() {
        let root = std::env::temp_dir().join(format!("flare-writer-{}", uuid::Uuid::new_v4()));
        let records = resolve_user_db_path(&root, "test", "app", "user")
            .with_file_name("extension_records.db");
        tokio::fs::create_dir_all(&records).await.unwrap();
        let open = || {
            open_account_store(&root, "test", "app", "user", async {
                Ok(Default::default())
            })
        };

        let error = open().await.err().expect("extension pool open must fail");
        assert_eq!(error.code(), Some(ErrorCode::ConfigurationError));
        assert!(error.to_string().contains("extension records pool failed"));
        tokio::fs::remove_dir(&records).await.unwrap();
        let recovered = open().await.unwrap();
        recovered.resources.unwrap().close().await;
        assert!(records.is_file());
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn sqlite_security_config_loads_or_creates_secure_key() {
        let store = VolatileSecureKeyStore::new();
        let descriptor = SecureKeyDescriptor::local_database("flare", "0", "hugo");

        let first = sqlite_security_config_from_secure_key_store(&store, &descriptor)
            .await
            .expect("first security config");
        let second = sqlite_security_config_from_secure_key_store(&store, &descriptor)
            .await
            .expect("second security config");
        let stored = store
            .get_secret(&descriptor)
            .await
            .expect("load stored key")
            .expect("stored key");

        assert!(first.is_encryption_required());
        assert_eq!(format!("{first:?}"), format!("{second:?}"));
        assert_eq!(stored.expose_secret().len(), LOCAL_DATABASE_KEY_BYTES);
    }
}
