use std::sync::Arc;

use flare_im_core_engine::Result;
use flare_im_core_engine::storage::AccountStoreResources;
use tokio::sync::{Semaphore, oneshot};
use wasm_bindgen::JsValue;

use super::host::{StorageAccount, call_host_void};

pub(super) struct AccountWriter {
    account: StorageAccount,
    release: Option<oneshot::Sender<()>>,
    released: Option<oneshot::Receiver<()>>,
}

impl AccountWriter {
    pub(super) async fn acquire(
        account: &StorageAccount,
        writes: Arc<Semaphore>,
    ) -> Result<Option<Self>> {
        let Some(release_writer) = account.acquire_writer().await? else {
            return Ok(None);
        };
        let (release, wait_for_close) = oneshot::channel();
        let (done, released) = oneshot::channel();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = wait_for_close.await;
            // Cancelled Rust calls can still own unfinished IndexedDB transactions.
            let _drained = writes.acquire().await;
            let _ = call_host_void(&release_writer, &JsValue::UNDEFINED).await;
            let _ = done.send(());
        });
        Ok(Some(Self {
            account: account.clone(),
            release: Some(release),
            released: Some(released),
        }))
    }

    fn start_close(&mut self) {
        self.account.retire();
        drop(self.release.take());
    }
}

#[async_trait::async_trait]
impl AccountStoreResources for AccountWriter {
    async fn close(&mut self) {
        self.start_close();
        if let Some(released) = self.released.as_mut() {
            let _ = released.await;
            self.released = None;
        }
    }
}

impl Drop for AccountWriter {
    fn drop(&mut self) {
        self.start_close();
    }
}
