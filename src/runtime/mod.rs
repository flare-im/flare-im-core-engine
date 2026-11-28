//! Runtime orchestration for the SDK.
//!
//! Runtime wires transport packets, sync orchestration, and reliable delivery
//! actors to application use cases. Runtime may depend on application services;
//! the application layer never depends on runtime.

pub(crate) mod assembler;
pub(crate) mod bundle_bridge;
mod dispatcher;
mod engine;
pub(crate) mod link;
pub(crate) mod plugin_host;
pub(crate) mod presence;
pub mod push;
mod reliable_queue;
pub mod server_clock;
pub(crate) mod session;
pub(crate) mod session_guard;
pub(crate) mod sync;
pub mod token_provider;
pub(crate) mod view;

pub use crate::domain::SdkState;
pub use dispatcher::Dispatcher;
pub(crate) use dispatcher::TenantNoticePort;
pub use engine::SdkEngine;
pub(crate) use engine::SdkEngineConfig;
pub(crate) use reliable_queue::{ReliableSendQueue, ReliableSendQueueConfig};
pub use server_clock::ServerClock;
