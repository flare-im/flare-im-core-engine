//! Production wasm session — mirrors Tauri `SdkState`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

use flare_im_core_engine::Result;
use flare_im_core_engine::SharedEventReceiver;
use flare_im_core_engine::client::{IMClient, LoginDbKind, SdkConfigOverlay};
use flare_im_core_engine_bindings_runtime::invocation::InvocationRegistry;
use flare_im_core_engine_bindings_runtime::{InvokeSession, SessionTaskSlot};
use flare_im_core_engine_storage_indexeddb::IndexedDbAccountStore;
use flare_im_transport::client::wasm_tokio::spawn_detached;

use super::events::{clear_event_callback, forward_event_rx_to_js};
use super::picture_transcoder::clear_picture_drawer;
use super::token_refresh::clear_refresh_callback;

/// Host resources shared by Core and extension sign-in on one runtime.
#[derive(Clone)]
pub struct WasmSessionHost {
    pub(super) runtime_id: u64,
    pub(super) storage: Arc<IndexedDbAccountStore>,
    event_bridge: SessionTaskSlot,
}

impl WasmSessionHost {
    pub fn account_db(&self) -> LoginDbKind {
        LoginDbKind::Open(self.storage.clone())
    }

    pub fn attach_events(&self, rx: SharedEventReceiver) {
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        if self.event_bridge.replace_if(
            || !self.storage.is_closed() && !rx.is_retired(),
            move || {
                let _ = cancel_tx.send(());
            },
        ) {
            spawn_detached(forward_event_rx_to_js(self.runtime_id, rx, cancel_rx));
        }
    }

    fn close(&self) {
        self.storage.close();
        clear_event_callback(self.runtime_id);
        clear_refresh_callback(self.runtime_id);
        clear_picture_drawer(self.runtime_id);
        self.event_bridge.clear();
    }
}

pub struct WasmSdkState {
    pub host: WasmSessionHost,
    pub invocations: InvocationRegistry,
    pub(super) lifecycle: tokio::sync::Mutex<()>,
    client: IMClient,
}

impl WasmSdkState {
    pub fn new() -> Self {
        Self::with_client(IMClient::new())
    }

    pub fn with_client(client: IMClient) -> Self {
        Self {
            host: WasmSessionHost {
                runtime_id: NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed),
                storage: Arc::new(IndexedDbAccountStore::default()),
                event_bridge: SessionTaskSlot::default(),
            },
            invocations: InvocationRegistry::default(),
            lifecycle: tokio::sync::Mutex::new(()),
            client,
        }
    }

    pub fn client(&self) -> IMClient {
        self.client.clone()
    }

    pub async fn set_config(
        &self,
        environment: Option<String>,
        sdk_config: Option<SdkConfigOverlay>,
    ) -> Result<()> {
        self.client.init(environment, sdk_config).await
    }

    pub fn close(&self) {
        self.host.close();
        self.invocations.cancel_pending();
        self.client.extension_slots().clear();
    }

    pub async fn logout(&self) -> Result<()> {
        self.client.logout().await
    }
}

impl InvokeSession for WasmSdkState {
    fn client(&self) -> IMClient {
        self.client.clone()
    }
}

impl Default for WasmSdkState {
    fn default() -> Self {
        Self::new()
    }
}
