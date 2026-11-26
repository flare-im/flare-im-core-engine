//! 与 IO 相关的工具：后台任务、数据目录路径、原子文件写入、媒体时长探测、Core 令牌。

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod atomic_file;
pub mod background;
pub mod media_duration;
pub mod paths;
#[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
pub(crate) use crate::sqlite_test_adapter::provider as sqlite_store;
pub mod token;
pub(crate) use token::now_unix_secs;

pub use background::{BackgroundTask, spawn_background, spawn_background_task};
pub use paths::{
    default_sdk_data_root, dev_data_dir_relative_to_cwd, local_storage_scope,
    parse_data_url_to_path, resolve_sdk_data_root, sanitize_user_id_for_dir,
};
#[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
pub use sqlite_store::{
    open_sqlite_store_for_user, open_sqlite_store_for_user_with_secure_key_store,
    open_sqlite_store_for_user_with_security, open_sqlite_store_provider,
    open_sqlite_store_provider_with_security, sqlite_database_url_from_path,
    sqlite_security_config_from_secure_key_store,
};
pub use token::{CoreTokenConfig, generate_core_token};
