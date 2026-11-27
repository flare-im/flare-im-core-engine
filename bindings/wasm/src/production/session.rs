//! Production wasm session — mirrors Tauri `SdkState`.

use flare_im_core_engine_bindings_runtime::invocation::InvocationRegistry;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

use flare_im_core_engine::Result;
use flare_im_core_engine::client::api::{
    CapabilityApi, ConversationApi, MediaApi, MessageApi, MessageBuildApi,
};
use flare_im_core_engine::client::{ConnectedApis, IMClient, SdkConfigOverlay};
use flare_im_core_engine_bindings_runtime::{
    ExtensionSlots, InvokeSession, SessionSlot, SessionTaskSlot,
};

pub struct WasmSdkState {
    pub runtime_id: u64,
    pub disposed: AtomicBool,
    pub invocations: InvocationRegistry,
    client: IMClient,
    session: SessionSlot,
    event_bridge: SessionTaskSlot,
    /// Extension packs' state for this handle.
    pub extensions: ExtensionSlots,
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
            session: SessionSlot::default(),
            event_bridge: SessionTaskSlot::default(),
            extensions: ExtensionSlots::default(),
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

    pub async fn install_session(&self, apis: ConnectedApis) {
        self.session.install(&self.client, apis).await;
    }

    pub async fn clear_session(&self) {
        self.session.clear().await;
    }

    pub fn event_bridge(&self) -> SessionTaskSlot {
        self.event_bridge.clone()
    }

    pub fn clear_event_bridge(&self) {
        self.event_bridge.clear();
    }

    pub async fn logout(&self) -> Result<()> {
        self.clear_event_bridge();
        self.clear_session().await;
        self.client.logout().await
    }

    pub async fn message_api(&self) -> Result<MessageApi> {
        self.session.message_api(&self.client).await
    }

    pub async fn conversation_api(&self) -> Result<ConversationApi> {
        self.session.conversation_api(&self.client).await
    }

    pub async fn media_api(&self) -> Result<Arc<MediaApi>> {
        self.session.media_api(&self.client).await
    }

    pub async fn capability_api(&self) -> Result<Arc<CapabilityApi>> {
        self.session.capability_api(&self.client).await
    }

    pub async fn message_build_api(&self) -> Result<Arc<MessageBuildApi>> {
        self.session.message_build_api(&self.client).await
    }
}

impl InvokeSession for WasmSdkState {
    fn client(&self) -> IMClient {
        self.client.clone()
    }

    async fn message_api(&self) -> Result<MessageApi> {
        WasmSdkState::message_api(self).await
    }

    async fn message_build_api(&self) -> Result<Arc<MessageBuildApi>> {
        WasmSdkState::message_build_api(self).await
    }

    async fn conversation_api(&self) -> Result<ConversationApi> {
        WasmSdkState::conversation_api(self).await
    }

    async fn media_api(&self) -> Result<Arc<MediaApi>> {
        WasmSdkState::media_api(self).await
    }

    async fn capability_api(&self) -> Result<Arc<CapabilityApi>> {
        WasmSdkState::capability_api(self).await
    }

    async fn after_disconnect(&self) {
        WasmSdkState::clear_session(self).await;
    }

    fn extensions(&self) -> ExtensionSlots {
        self.extensions.clone()
    }
}

impl Default for WasmSdkState {
    fn default() -> Self {
        Self::new()
    }
}
