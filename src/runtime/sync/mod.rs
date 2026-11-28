//! 同步协议层：把传输包接到同步用例上。请求的构造与收发（`request`）、响应的解码与落库编排
//! （`adapter`）、Dispatcher 回调的响应处理端口，以及可注册给同步引擎的会话、消息、已读等任务。
//! 落库与收敛规则在 `application::commands::sync`，这里只负责协议。

mod adapter;
pub(crate) mod driver;
pub(crate) mod manager;
mod orchestrator;
mod request;
mod response_handler;
pub(crate) mod scheduler;
pub(crate) mod startup_timing;
pub mod tasks;

pub use adapter::SyncProtocolAdapter;
pub(crate) use request::SyncRequestUseCase;
pub use response_handler::SyncResponseHandler;
