use async_trait::async_trait;

use crate::domain::MessageTransportAction;
use crate::domain::message::model::{IMMessage, SendAck};
use crate::error::Result;

/// Only the upload intent is durable. The progress observer belongs to this session.
pub enum SendStage {
    Ready,
    Upload(Option<crate::domain::UploadProgressCallback>),
    Uploaded { enqueued_at_ms: u64 },
}

/// Domain port for reliable outbound delivery.
///
/// Application use cases depend on this port; the runtime owns the concrete
/// actor implementation.
#[async_trait]
pub trait ReliableSendQueuePort: Send + Sync {
    async fn enqueue(&self, message: IMMessage, stage: SendStage) -> Result<()>;

    async fn cancel_upload(&self, client_msg_id: &str) -> Result<bool>;

    async fn on_ack(&self, ack: SendAck) -> Result<()>;

    async fn reset_pending_on_login(&self) -> Result<Vec<String>>;
}

/// Reactions and delete-for-me, already applied locally: kept in the account store until the
/// server answers, sent again when the link comes back.
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub(crate) trait MessageActionQueuePort: Send + Sync {
    /// Keeps `action` and sends what is pending. `Ok` once the server took it, or while it waits
    /// for the link. Only the server's refusal of this action is an error; a refused reaction has
    /// already been undone locally.
    async fn submit(&self, action: MessageTransportAction) -> Result<()>;
}
