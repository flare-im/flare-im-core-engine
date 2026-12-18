use super::{StorageAccount, account_writes, await_storage_write, host, reserve_write};
use async_trait::async_trait;
use flare_im_core_engine::Result;
use flare_im_core_engine::storage::{MediaCacheInvalidator, SentPictureCacheWriter};

#[async_trait]
impl MediaCacheInvalidator for StorageAccount {
    async fn invalidate(&self, file_id: &str) -> Result<()> {
        let account = self.clone();
        let file_id = file_id.to_owned();
        await_storage_write(
            async move { host::invalidate_media_cache(&account, &file_id).await },
            None,
        )
        .await
    }
}

#[async_trait]
impl SentPictureCacheWriter for StorageAccount {
    async fn cache_sent_picture(&self, file_id: &str, bytes: &[u8], mime_type: &str) -> Result<()> {
        self.ensure_open()?;
        let ownership = reserve_write(&account_writes(&self.scope)).await?;
        let account = self.clone();
        let file_id = file_id.to_owned();
        let bytes = bytes.to_vec();
        let mime_type = mime_type.to_owned();
        await_storage_write(
            async move { host::cache_sent_picture(&account, &file_id, &bytes, &mime_type).await },
            Some(ownership),
        )
        .await
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/storage/indexeddb/provider/media_cache_tests.rs"]
mod tests;
