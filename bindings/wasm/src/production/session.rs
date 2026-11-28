//! Production wasm session — mirrors Tauri `SdkState`.

use flare_im_core_engine_bindings_runtime::invocation::InvocationRegistry;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

use flare_im_core_engine::Result;
use flare_im_core_engine::client::{IMClient, SdkConfigOverlay};
use flare_im_core_engine_bindings_runtime::{InvokeSession, SessionTaskSlot};

pub struct WasmSdkState {
    pub runtime_id: u64,
    pub disposed: AtomicBool,
    pub invocations: InvocationRegistry,
    client: IMClient,
    event_bridge: SessionTaskSlot,
}

impl WasmSdkState {
    pub fn new() -> Self {
        Self::with_client(IMClient::new())
    }

    pub fn with_client(client: IMClient) -> Self {
        Self {
            runtime_id: NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed),
            disposed: AtomicBool::new(false),
            invocations: InvocationRegistry::default(),
            client,
            event_bridge: SessionTaskSlot::default(),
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

    pub fn event_bridge(&self) -> SessionTaskSlot {
        self.event_bridge.clone()
    }

    pub fn clear_event_bridge(&self) {
        self.event_bridge.clear();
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
