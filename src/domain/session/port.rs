//! Contracts implemented by the runtime or by the SDK host.

use std::future::Future;
use std::pin::Pin;

use crate::error::{CoreSdkError, Result};

#[async_trait::async_trait]
pub trait CurrentUser: Send + Sync {
    async fn current_user_id(&self) -> String;
}

/// Whether an account session has ended, with a wait that wakes on retirement.
#[async_trait::async_trait]
pub trait SessionScope: Send + Sync {
    fn is_ended(&self) -> bool;
    async fn ended(&self);
}

#[async_trait::async_trait]
pub trait SessionGeneration: Send + Sync {
    fn is_current(&self) -> bool;
    #[cfg(target_arch = "wasm32")]
    fn captured_generation(&self) -> Option<u64>;
    async fn capture_user(&self) -> Result<Option<String>>;
    async fn ensure_unchanged(&self, expected_user: Option<&str>) -> Result<()>;
    async fn wait_until_session_changes(&self, expected_user: &str);
    fn session_changed_error(&self) -> CoreSdkError;
}

pub type BoxFutureResult = Pin<Box<dyn Future<Output = Result<()>> + Send + 'static>>;

#[cfg(not(target_arch = "wasm32"))]
pub type TaskFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
#[cfg(target_arch = "wasm32")]
pub type TaskFuture = Pin<Box<dyn Future<Output = ()> + 'static>>;

/// Launches a browser-local task, which may hold JavaScript handles across await points.
#[cfg(target_arch = "wasm32")]
pub(crate) type LocalTaskSpawner = fn(TaskFuture);

/// Cancellation handle for session-owned workers.
pub trait TaskHandle: Send + Sync {
    fn abort(&self);
}

pub trait TaskSpawner: Send + Sync {
    fn spawn(&self, name: &'static str, task: BoxFutureResult);
    fn detach(&self, task: TaskFuture);
    fn track(&self, task: TaskFuture) -> Box<dyn TaskHandle>;
}

/// 宿主托管令牌时的连接令牌续期回调。
///
/// 核心自己只会向 SDK 托管的签发端点换令牌（`AccessTokenIssuer`，要配
/// `auth`）。令牌由宿主递进来时（例如业务后端连同 IM 连接令牌一起签发），
/// 核心没有渠道换新：连接一断，重连就一直拿着那枚过期令牌去撞网关，网关回通用的鉴权失败，
/// 核心只记日志、不发任何事件，宿主也就无从知道该续期了。实测 web 端因此两个多小时重连
/// 三百多次、始终连不上。
///
/// 装上这个回调后，重连被网关按鉴权拒绝时核心会向宿主要一枚新的，换到了就立刻用它重连。
/// 宿主负责单飞与防重放：刷新令牌通常是一次性的，同一枚被换两次会被服务端当成泄露。
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
pub trait ConnectTokenRefresher: Send + Sync {
    /// 换到新令牌时返回新值。暂时无法续期时返回原令牌，核心退避重连。
    /// 会话已失效或无法再续期时返回 `None`。空令牌也按失效处理。
    async fn refresh_connect_token(&self) -> Option<String>;
}
