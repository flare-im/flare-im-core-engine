//! 有限状态机（FSM）
//!
//! 消息、同步两类状态；转移显式定义、由事件触发，保证流程不乱。连接的生命周期由
//! `runtime::link` 的链路状态机负责。

pub use crate::domain::message::model::state::{MessageState, MessageStateEvent, MessageStateFsm};
pub use crate::domain::sync::model::state::{SyncFsm, SyncState, SyncTransition};
