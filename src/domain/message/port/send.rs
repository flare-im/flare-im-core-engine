//! Outbound message mutation transport.
use async_trait::async_trait;
use std::time::Duration;

use crate::domain::MessageTransportAction;
use crate::error::Result;

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub(crate) trait MessageRetentionPort: Send + Sync {
    async fn consume(
        &self,
        recipient: &str,
        conversation_id: &str,
        message_id: &str,
    ) -> Result<crate::domain::message::model::retention::ConsumedMessage>;
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub(crate) trait MessageTransportPort: Send + Sync {
    async fn send_action(&self, action: &MessageTransportAction, timeout: Duration) -> Result<()>;
    /// Sends `action` and waits for the server's answer. `MESSAGE_SEND_FAILED` is the server's
    /// refusal; `NOT_CONNECTED`, `CONNECTION_FAILED` and `OPERATION_TIMEOUT` leave the outcome open.
    async fn send_action_confirmed(
        &self,
        action: &MessageTransportAction,
        timeout: Duration,
    ) -> Result<()>;
    async fn send_read_ack(&self, device_id: &str, conversation_id: &str, seq: u64) -> Result<()>;
    async fn send_typing_best_effort(
        &self,
        conversation_id: &str,
        user_id: &str,
        device_id: &str,
        typing: bool,
    ) -> Result<()>;
}

/// Time and identifier generation selected by the public message builder's assembly.
pub trait MessageIdentity: Clone + std::fmt::Debug {
    fn now_ms() -> u64;
    fn next_client_id() -> String;
}

/// 插件卡片能不能转发：它在当前授权目录里的 message-content 贡献声明了 `forwardable`。
#[async_trait::async_trait]
pub(crate) trait ForwardableCards: Send + Sync {
    async fn forwardable(&self, card: &flare_im_plugin_sdk_protocol::ui::PluginMessage) -> bool;
}
