use async_trait::async_trait;

use crate::domain::MessageTransportAction;
use crate::domain::message::model::{IMMessage, SendAck};
use crate::error::Result;

/// Domain port for reliable outbound delivery.
///
/// Application use cases depend on this port; the runtime owns the concrete
/// actor implementation.
#[async_trait]
pub trait ReliableSendQueuePort: Send + Sync {
    /// True when enqueue owns the first conversation row and its message preview.
    fn projects_outgoing_conversation(&self) -> bool {
        false
    }

    async fn enqueue(&self, message: IMMessage) -> Result<()>;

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
