use async_trait::async_trait;

use crate::domain::error::Result;
use crate::domain::message::model::{IMMessage, SendAck};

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
