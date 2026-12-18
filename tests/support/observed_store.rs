use std::path::Path;
use std::sync::{Arc, Mutex};

use flare_im_core_engine::Result;
use flare_im_core_engine::client::LoginDbKind;
use flare_im_core_engine::storage::{AccountStoreOpener, StoreProvider};

/// Lets the fixture inspect the original provider at the host storage boundary.
pub struct ObservedStore {
    opener: Arc<dyn AccountStoreOpener>,
    opened: Mutex<Option<StoreProvider>>,
}

impl ObservedStore {
    pub fn wrap(db: LoginDbKind) -> (LoginDbKind, Arc<Self>) {
        let LoginDbKind::Open(opener) = db else {
            panic!("expected an account store opener");
        };
        let observer = Arc::new(Self {
            opener,
            opened: Mutex::new(None),
        });
        (LoginDbKind::Open(observer.clone()), observer)
    }

    pub fn opened(&self) -> StoreProvider {
        self.opened.lock().unwrap().clone().expect("account opened")
    }
}

#[async_trait::async_trait]
impl AccountStoreOpener for ObservedStore {
    async fn open(
        &self,
        root: &Path,
        app: &str,
        user: &str,
        #[cfg(target_arch = "wasm32")] deployment: Option<String>,
    ) -> Result<StoreProvider> {
        let stores = self
            .opener
            .open(
                root,
                app,
                user,
                #[cfg(target_arch = "wasm32")]
                deployment,
            )
            .await?;
        *self.opened.lock().unwrap() = Some(stores.clone());
        Ok(stores)
    }

    fn credential_store(
        &self,
        app: &str,
    ) -> Option<(
        Arc<dyn flare_im_core_engine::storage::SecureKeyStore>,
        String,
        String,
    )> {
        self.opener.credential_store(app)
    }
}
