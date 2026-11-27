//! 会话连接态与当前用户 ID 存储（runtime 写入，各层读取）。

use std::sync::Arc;
use tokio::sync::RwLock;

/// 粗粒度的会话连接态，由链路状态机的对外阶段派生（`connection://status` 才是对外的连接状态）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdkState {
    Disconnected,
    Connecting,
    Connected,
    Ready,
    Reconnecting,
}

impl SdkState {
    pub(crate) fn as_u8(self) -> u8 {
        match self {
            SdkState::Disconnected => 0,
            SdkState::Connecting => 1,
            SdkState::Connected => 2,
            SdkState::Ready => 3,
            SdkState::Reconnecting => 4,
        }
    }

    pub(crate) fn from_u8(value: u8) -> Self {
        match value {
            1 => SdkState::Connecting,
            2 => SdkState::Connected,
            3 => SdkState::Ready,
            4 => SdkState::Reconnecting,
            _ => SdkState::Disconnected,
        }
    }
}

/// 当前用户 ID 存储（连接后由 runtime 写入）
pub type CurrentUserIdStore = Arc<RwLock<String>>;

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
    /// 返回当前可用的连接令牌（刷新成功后是新的那枚）；会话已失效、换不到时返回 `None`。
    ///
    /// 核心只在返回值与手上那枚不同时才当作「换到了」，所以刷新没成功时原样返回旧的也可以。
    async fn refresh_connect_token(&self) -> Option<String>;
}
