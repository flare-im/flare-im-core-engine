use super::IMClient;
use crate::error::Result;
use std::sync::Arc;

pub use crate::runtime::session::media::{
    FileDownloadProgress, FileDownloadProgressCallback, MediaApi, MessageMediaReference,
    UploadPhase, UploadProgress, UploadProgressCallback,
};

impl IMClient {
    /// 获取媒体 API 门面（上传/删除）。
    pub fn media(&self) -> Result<Arc<MediaApi>> {
        Ok(self.runtime.connected_apis_sync()?.media_api.clone())
    }
}
