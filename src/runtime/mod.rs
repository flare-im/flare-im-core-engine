//! Runtime orchestration for the SDK.
//!
//! Runtime wires transport packets, sync orchestration, and reliable delivery
//! actors to application use cases. Runtime may depend on application services;
//! the application layer never depends on runtime.

pub(crate) mod assembler;
pub(crate) mod conversation;
mod dispatcher;
mod engine;
pub(crate) mod event_bus;
pub(crate) mod executor;
pub(crate) mod extension;
pub(crate) mod link;
pub(crate) mod notification;
pub(crate) mod presence;
mod reliable_queue;
pub(crate) mod session;
pub(crate) mod sync;
pub(crate) mod timeline;

pub use crate::domain::SdkState;
pub use dispatcher::Dispatcher;
pub(crate) use dispatcher::{AppNoticePort, LinkInbound};
pub use engine::SdkEngine;
pub(crate) use engine::SdkEngineConfig;
pub(crate) use reliable_queue::{MessageActionQueue, ReliableSendQueue, ReliableSendQueueConfig};

pub(crate) mod media;
