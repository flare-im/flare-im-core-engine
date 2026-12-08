use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use flare_im_core_engine::storage::AccountStoreResources;
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};
use sqlx::SqlitePool;

pub(super) struct SqliteAccountResources {
    writer: Option<File>,
    pools: Vec<SqlitePool>,
}

impl SqliteAccountResources {
    pub(super) async fn acquire(db_path: &Path) -> Result<(Self, PathBuf)> {
        let directory = db_path
            .parent()
            .ok_or_else(|| config("Invalid account database path"))?;
        let filename = db_path
            .file_name()
            .ok_or_else(|| config("Invalid account database path"))?;
        tokio::fs::create_dir_all(directory).await.map_err(config)?;
        let directory = tokio::fs::canonicalize(directory).await.map_err(config)?;
        let writer = tokio::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("account-writer.lock"))
            .await
            .map_err(config)?
            .into_std()
            .await;
        writer.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => {
                CoreSdkError::localized(ErrorCode::LocalStoreInUse, "sdk.storage.account_in_use")
            }
            TryLockError::Error(error) => config(error),
        })?;
        Ok((
            Self {
                writer: Some(writer),
                pools: Vec::new(),
            },
            directory.join(filename),
        ))
    }

    pub(super) fn retain_pool(&mut self, pool: &SqlitePool) {
        self.pools.push(pool.clone());
    }
}

#[async_trait::async_trait]
impl AccountStoreResources for SqliteAccountResources {
    async fn close(&mut self) {
        close_pools(&self.pools).await;
        drop(self.writer.take());
    }
}

impl Drop for SqliteAccountResources {
    fn drop(&mut self) {
        let writer = self.writer.take();
        if let Some(writer) = writer
            && !self.pools.is_empty()
        {
            let pools = std::mem::take(&mut self.pools);
            for pool in &pools {
                drop(pool.close());
            }
            super::runtime::spawn_background(async move {
                close_pools(&pools).await;
                drop(writer);
            });
        }
    }
}

async fn close_pools(pools: &[SqlitePool]) {
    let closing: Vec<_> = pools.iter().map(SqlitePool::close).collect();
    for closed in closing {
        closed.await;
    }
}

fn config(error: impl std::fmt::Display) -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::ConfigurationError,
        format!("SQLite account storage: {error}"),
    )
}
