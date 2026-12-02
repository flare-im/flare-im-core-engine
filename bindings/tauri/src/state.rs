//! Tauri host state. The Core client owns the session and its API handles.

use std::sync::{Arc, Mutex};

use flare_im_core_engine::Result;
use flare_im_core_engine::client::api::{
    CapabilityApi, ConversationApi, MediaApi, MessageApi, MessageBuildApi, PresenceApi,
};
use flare_im_core_engine::client::{HostTokenBroker, IMClient, SdkConfigOverlay};
use flare_im_core_engine_bindings_runtime::{
    ExtensionDispatcher, ExtensionSlots, InvokeSession, SessionTaskSlot,
};

/// 由 `tauri::Builder::manage(SdkState::new())` 注入。
pub struct SdkState {
    client: IMClient,
    event_bridge: SessionTaskSlot,
    /// 前端装了连接令牌续期回调时的配对表（见 `sdk_set_connect_token_refresher`）。
    token_broker: Mutex<Option<HostTokenBroker>>,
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
            event_bridge: SessionTaskSlot::default(),
            token_broker: Mutex::new(None),
        }
    }

    /// Routes this state's `sdk_invoke_json` calls under `namespace` to `dispatcher`
    /// ([`flare_im_core_engine_bindings_runtime::register_extension_dispatcher`]), so the frontend
    /// keeps one command for Core and extension operations.
    pub fn with_extension_dispatcher(
        self,
        namespace: &str,
        dispatcher: Arc<dyn ExtensionDispatcher>,
    ) -> Result<Self> {
        flare_im_core_engine_bindings_runtime::register_extension_dispatcher(
            &self.extensions(),
            namespace,
            dispatcher,
        )?;
        Ok(self)
    }

    /// The extension state slots extension dispatchers receive.
    pub fn extensions(&self) -> ExtensionSlots {
        self.client.extension_slots()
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

    pub fn event_bridge(&self) -> SessionTaskSlot {
        self.event_bridge.clone()
    }

    pub fn clear_event_bridge(&self) {
        self.event_bridge.clear();
    }

    pub(crate) fn release(&self) {
        self.event_bridge.close();
        self.set_token_broker(None);
        self.extensions().clear();
        tauri::async_runtime::block_on(async {
            self.client.set_connect_token_refresher(None).await;
            // Keep the persisted sign-in available on the next launch.
            if let Err(error) = self.client.disconnect().await {
                tracing::warn!(%error, "failed to stop the SDK link on application exit");
            }
        });
    }

    pub async fn logout(&self) -> Result<()> {
        self.client.logout().await
    }

    pub async fn message_api(&self) -> Result<MessageApi> {
        InvokeSession::message_api(self).await
    }

    pub async fn conversation_api(&self) -> Result<ConversationApi> {
        InvokeSession::conversation_api(self).await
    }

    pub async fn media_api(&self) -> Result<Arc<MediaApi>> {
        InvokeSession::media_api(self).await
    }

    pub async fn capability_api(&self) -> Result<Arc<CapabilityApi>> {
        InvokeSession::capability_api(self).await
    }

    pub async fn presence_api(&self) -> Result<Arc<PresenceApi>> {
        Ok(self.client.connected_apis().await?.presence_api)
    }

    pub async fn message_build_api(&self) -> Result<Arc<MessageBuildApi>> {
        InvokeSession::message_build_api(self).await
    }
}

impl InvokeSession for SdkState {
    fn client(&self) -> IMClient {
        self.client.clone()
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
        let pure = SdkState::new();
        let error = invoke_api_id_json(&pure, "tauri-test.item.get", "{}")
            .await
            .unwrap_err();
        assert_eq!(
            error.code(),
            Some(flare_im_core_engine::ErrorCode::OperationNotSupported)
        );
    }
}
