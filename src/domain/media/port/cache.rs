use async_trait::async_trait;

use crate::domain::MediaCacheEntryVo;
use crate::error::Result;

/// The account's device copies of a file, including those held by a browser host.
#[async_trait]
pub trait MediaCacheInvalidator: Send + Sync {
    async fn invalidate(&self, file_id: &str) -> Result<()>;
}

/// Non-blocking background prefetch of stable public media URLs into the local media cache.
pub trait PublicMediaPrefetch: Send + Sync {
    fn prefetch_public_media(&self, urls: Vec<String>);

    fn forget_public_media(&self, _urls: &[String]) {}
}

#[async_trait]
impl<T: MediaCacheStore + ?Sized> MediaCacheInvalidator for T {
    async fn invalidate(&self, file_id: &str) -> Result<()> {
        self.remove(file_id).await
    }
}

/// Admission of uploaded picture bytes into the browser host's media cache.
#[cfg(target_arch = "wasm32")]
#[async_trait]
pub trait SentPictureCacheWriter: Send + Sync {
    async fn cache_sent_picture(&self, file_id: &str, bytes: &[u8], mime_type: &str) -> Result<()>;
}

/// 媒体文件本地缓存端口：持久化 file_id 与落盘路径对照（通常由 SQLite + 文件系统实现）。
#[async_trait]
pub trait MediaCacheStore: Send + Sync {
    /// Remember a local upload source by its assigned remote ID, independently of cached bytes.
    async fn remember_upload_source(&self, _file_id: &str, _path: &str) -> Result<()> {
        Ok(())
    }

    async fn upload_source(&self, _file_id: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// 返回仍存在于磁盘上的缓存；文件缺失时清理脏行并返回 `None`。
    async fn get_cached(&self, file_id: &str) -> Result<Option<MediaCacheEntryVo>>;

    /// Reads the indexed copy without repairing, touching or downloading it.
    async fn read_cache_entry(&self, _file_id: &str) -> Result<Option<MediaCacheEntryVo>> {
        Err(crate::error::CoreSdkError::localized(
            crate::error::ErrorCode::OperationNotSupported,
            "local media cache lookup unavailable",
        ))
    }

    /// Returns an existing cache file for display without updating the cache or its files.
    async fn cached_file_path(&self, file_id: &str) -> Result<Option<String>>;

    /// The cached copies among `file_ids` that are still on disk, by file id: what a timeline
    /// read shows. Stores answer in one lookup; this default asks one file at a time.
    async fn cached_file_paths(
        &self,
        file_ids: &[&str],
    ) -> Result<std::collections::HashMap<String, String>> {
        let mut paths = std::collections::HashMap::new();
        for file_id in file_ids {
            if let Some(path) = self.cached_file_path(file_id).await? {
                paths.insert((*file_id).to_owned(), path);
            }
        }
        Ok(paths)
    }

    /// 将字节写入缓存目录并 upsert 对照表。
    async fn put_bytes(
        &self,
        file_id: &str,
        data: &[u8],
        mime_type: &str,
    ) -> Result<MediaCacheEntryVo>;

    /// 删除记录；若本地文件存在则一并删除（忽略文件删除错误）。
    async fn remove(&self, file_id: &str) -> Result<()>;

    /// 写入缓存前的暂存目录（与缓存根同一文件系统，暂存文件可直接改名进缓存）。
    async fn staging_dir(&self) -> Result<std::path::PathBuf>;

    /// 把磁盘上的文件登记进缓存：`move_source` 为真时改名搬入（暂存文件），否则复制一份。
    async fn put_file(
        &self,
        file_id: &str,
        source: &std::path::Path,
        mime_type: &str,
        move_source: bool,
    ) -> Result<MediaCacheEntryVo>;
}
