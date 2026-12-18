#![cfg(target_arch = "wasm32")]
//! Browser IndexedDB-backed storage adapter for the WASM SDK binding.

mod account_writer;
pub mod extension_records;
mod host;
mod plugin_bundle_storage;
mod plugin_command;
mod plugin_consent;
mod provider;

use flare_im_core_engine::storage::{
    AccountStoreOpener, AccountStoreResources, OpenedAccountStore, StoreProvider,
};
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};
use std::sync::Arc;
use wasm_bindgen::JsValue;

/// The persistence host owned by one browser runtime, used by its account stores.
#[derive(Default)]
pub struct IndexedDbAccountStore {
    host: Arc<host::StorageHost>,
}

impl IndexedDbAccountStore {
    pub fn set_host(&self, host: &JsValue) -> flare_im_core_engine::Result<()> {
        self.host.set(host)
    }

    pub fn clear_host(&self) {
        self.host.clear();
    }

    pub fn host_configured(&self) -> bool {
        self.host.configured()
    }

    pub fn close(&self) {
        self.host.close();
    }

    pub fn is_closed(&self) -> bool {
        self.host.is_closed()
    }

    async fn open_account(
        &self,
        app: &str,
        user: &str,
        deployment: Option<&str>,
        managed: bool,
    ) -> Result<OpenedAccountStore> {
        let namespace = match deployment {
            Some(identity) => format!("flare-im-core-sdk:web:{identity}"),
            None if !self.host.configured() => "flare-im-core-sdk:web-memory".to_owned(),
            None => {
                return Err(CoreSdkError::localized(
                    ErrorCode::ConfigurationError,
                    "IndexedDB storage requires a Core deployment",
                ));
            }
        };
        let scope = flare_im_core_engine::storage::local_storage_scope(&namespace, app, user);
        let account = host::StorageAccount::new(self.host.clone(), scope);
        let user = user.trim().to_owned();
        let (tx, rx) = tokio::sync::oneshot::channel();
        wasm_bindgen_futures::spawn_local(async move {
            let result = async {
                account.ensure_open()?;
                let writes = provider::account_writes(&account.scope);
                let mut writer = if managed {
                    account_writer::AccountWriter::acquire(&account, writes.clone()).await?
                } else {
                    None
                };
                match provider::build_account_store(account, user, writes).await {
                    Ok(stores) => Ok(OpenedAccountStore {
                        stores,
                        resources: writer
                            .map(|writer| Box::new(writer) as Box<dyn AccountStoreResources>),
                    }),
                    Err(error) => {
                        if let Some(writer) = writer.as_mut() {
                            writer.close().await;
                        }
                        Err(error)
                    }
                }
            }
            .await;
            let _ = tx.send(result);
        });
        rx.await
            .map_err(|_| CoreSdkError::system("IndexedDB open cancelled"))?
    }
}

#[async_trait::async_trait]
impl AccountStoreOpener for IndexedDbAccountStore {
    async fn open(
        &self,
        _data_root: &std::path::Path,
        app: &str,
        user: &str,
        deployment: Option<String>,
    ) -> Result<StoreProvider> {
        Ok(self
            .open_account(app, user, deployment.as_deref(), false)
            .await?
            .stores)
    }

    async fn open_managed(
        &self,
        _data_root: &std::path::Path,
        app: &str,
        user: &str,
        deployment: Option<String>,
    ) -> Result<OpenedAccountStore> {
        self.open_account(app, user, deployment.as_deref(), true)
            .await
    }
}
