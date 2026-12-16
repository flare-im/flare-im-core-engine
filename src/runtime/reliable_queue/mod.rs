//! 可靠发送队列（Reliable Queue）
//!
//! 流程：enqueue → send → ack → remove；含 retry、timeout 与持久化。
//! 保证不丢消息、断线可恢复；未确认消息落 domain PendingSendReader/PendingSendWriter。
//! 表情回应与仅自己删除另由 [`MessageActionQueue`] 保留到服务端答复。

mod actions;
mod actor;

pub(crate) use actions::MessageActionQueue;
pub use actor::{ReliableSendQueue, ReliableSendQueueConfig};
