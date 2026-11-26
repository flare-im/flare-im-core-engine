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
