use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{Arc, Mutex},
};

use futures::future::{AbortHandle, Abortable};

use crate::domain::media::port::{
    MediaServiceAdapter, ProcessedMedia, UploadProgressSink, UploadTransferPort,
};
use crate::domain::{UploadOptions, UploadedMedia};
use crate::error::{CoreSdkError, ErrorCode, Result};

pub(super) struct UploadTransfers {
    handler: Arc<dyn MediaServiceAdapter>,
    active: Mutex<HashMap<String, AbortHandle>>,
}

impl UploadTransfers {
    pub(super) fn new(handler: Arc<dyn MediaServiceAdapter>) -> Self {
        Self {
            handler,
            active: Mutex::default(),
        }
    }
}

struct ActiveUpload<'a> {
    transfers: &'a Mutex<HashMap<String, AbortHandle>>,
    id: String,
}

impl Drop for ActiveUpload<'_> {
    fn drop(&mut self) {
        self.transfers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.id);
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl UploadTransferPort for UploadTransfers {
    fn cancel(&self, id: &str) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .is_some_and(|handle| {
                handle.abort();
                true
            })
    }

    async fn upload(
        &self,
        media: ProcessedMedia,
        options: Option<UploadOptions>,
        progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        let id = options
            .as_ref()
            .and_then(|options| options.transfer_id.clone());
        let upload = self.handler.upload(media, options, progress);
        let Some(id) = id else {
            return upload.await;
        };
        if id.trim() != id || id.is_empty() || id.len() > 128 {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "invalid transfer id",
            ));
        }
        let (handle, cancel) = AbortHandle::new_pair();
        {
            let mut transfers = self.active.lock().unwrap_or_else(|p| p.into_inner());
            match transfers.entry(id.clone()) {
                Entry::Vacant(slot) => {
                    slot.insert(handle);
                }
                Entry::Occupied(_) => {
                    return Err(CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        "upload already active",
                    ));
                }
            }
        }
        let _active = ActiveUpload {
            transfers: &self.active,
            id,
        };
        Abortable::new(upload, cancel)
            .await
            .map_err(|_| CoreSdkError::localized(ErrorCode::OperationFailed, "upload cancelled"))?
    }
}
