//! Tauri `State`：持有唯一 [`IMClient`] 与登录后的 [`ConnectedApis`] 快照。
//!
//! 热路径优先读 `session` 缓存；未安装或代际变化时回退 `IMClient::connected_apis()` 并自动刷新，
//! 避免 `sdk_login` 返回前同步事件触发 IPC 时报「未登录或会话未就绪」。

use std::sync::{Arc, Mutex};

use flare_im_core_engine::Result;
use flare_im_core_engine::client::api::{
    CapabilityApi, ConversationApi, MediaApi, MessageApi, MessageBuildApi, PresenceApi,
};
use flare_im_core_engine::client::{ConnectedApis, HostTokenBroker, IMClient, SdkConfigOverlay};
use flare_im_core_engine::prelude::StoreProvider;
use flare_im_core_engine_bindings_runtime::{
    ExtensionDispatcher, ExtensionSlots, InvokeSession, SessionSlot, SessionTaskSlot,
};

/// 由 `tauri::Builder::manage(SdkState::new())` 注入。
pub struct SdkState {
    client: IMClient,
    session: SessionSlot,
    event_bridge: SessionTaskSlot,
    /// 前端装了连接令牌续期回调时的配对表（见 `sdk_set_connect_token_refresher`）。
    token_broker: Mutex<Option<HostTokenBroker>>,
    /// Extension packs' state for this app's one client.
    extensions: ExtensionSlots,
}

impl SdkState {
    pub fn new() -> Self {
        Self::with_client(IMClient::new())
    }

    /// State over a client the app or an extension pack prepared, for example one that
    /// installed its extension with [`IMClient::add_extension`].
    pub fn with_client(client: IMClient) -> Self {
        Self {
            client,
            session: SessionSlot::default(),
            event_bridge: SessionTaskSlot::default(),
            token_broker: Mutex::new(None),
            extensions: ExtensionSlots::default(),
        }
    }

    /// Routes `sdk_invoke_json` calls under `namespace` to `dispatcher`
    /// ([`flare_im_core_engine_bindings_runtime::register_extension_dispatcher`]), so the frontend
    /// keeps one command for Core and extension operations.
    pub fn with_extension_dispatcher(
        self,
        namespace: &str,
        dispatcher: Arc<dyn ExtensionDispatcher>,
    ) -> Result<Self> {
        flare_im_core_engine_bindings_runtime::register_extension_dispatcher(
            namespace, dispatcher,
        )?;
        Ok(self)
    }

    /// The extension state slots extension dispatchers receive.
    pub fn extensions(&self) -> ExtensionSlots {
        self.extensions.clone()
    }

    pub fn set_token_broker(&self, broker: Option<HostTokenBroker>) {
        if let Ok(mut slot) = self.token_broker.lock() {
            *slot = broker;
        }
    }

    pub fn token_broker(&self) -> Option<HostTokenBroker> {
        self.token_broker.lock().ok().and_then(|slot| slot.clone())
    }

    /// O(1)：`IMClient` 为 `Arc` 浅拷贝。
    #[inline]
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

    pub async fn config_snapshot(&self) -> (Option<String>, Option<SdkConfigOverlay>) {
        self.client.config_snapshot().await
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

    pub async fn presence_api(&self) -> Result<Arc<PresenceApi>> {
        self.session.presence_api(&self.client).await
    }

    pub async fn message_build_api(&self) -> Result<Arc<MessageBuildApi>> {
        self.session.message_build_api(&self.client).await
    }

    pub async fn stores(&self) -> Result<StoreProvider> {
        self.client.stores_async().await
    }
}

impl InvokeSession for SdkState {
    fn client(&self) -> IMClient {
        self.client.clone()
    }

    async fn message_api(&self) -> Result<MessageApi> {
        SdkState::message_api(self).await
    }

    async fn message_build_api(&self) -> Result<Arc<MessageBuildApi>> {
        SdkState::message_build_api(self).await
    }

    async fn conversation_api(&self) -> Result<ConversationApi> {
        SdkState::conversation_api(self).await
    }

    async fn media_api(&self) -> Result<Arc<MediaApi>> {
        SdkState::media_api(self).await
    }

    async fn capability_api(&self) -> Result<Arc<CapabilityApi>> {
        SdkState::capability_api(self).await
    }

    async fn after_disconnect(&self) {
        SdkState::clear_session(self).await;
    }

    fn extensions(&self) -> ExtensionSlots {
        self.extensions.clone()
    }
}

impl Default for SdkState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flare_im_core_engine::serde_json::{Value, json};
    use flare_im_core_engine_bindings_runtime::{ExtensionCall, invoke_api_id_json};

    struct Pack;

    #[async_trait::async_trait]
    impl ExtensionDispatcher for Pack {
        async fn dispatch(&self, call: ExtensionCall<'_>) -> Result<Value> {
            let seen = call
                .extensions
                .get_or_insert_with(|| String::from("attached"));
            Ok(json!({ "op": call.operation, "state": seen.as_str() }))
        }
    }

    /// `sdk_invoke_json` runs `invoke_api_id_json` on this state: a pack registered through the
    /// state answers its namespace with the state's slots; Core operations stay Core's.
    #[tokio::test]
    async fn sdk_invoke_json_routes_registered_namespaces() {
        let state = SdkState::with_client(IMClient::new())
            .with_extension_dispatcher("tauri-test", Arc::new(Pack))
            .unwrap();
        let reply = invoke_api_id_json(&state, "tauri-test.item.get", "{}")
            .await
            .unwrap();
        assert_eq!(
            reply.payload,
            json!({"op": "tauri-test.item.get", "state": "attached"})
        );
        assert!(state.extensions().get::<String>().is_some());
        let status = invoke_api_id_json(&state, "connection.get_status", "{}")
            .await
            .unwrap();
        assert_eq!(status.payload["phase"], "idle");
        flare_im_core_engine_bindings_runtime::unregister_extension_dispatcher("tauri-test");
    }
}
