//! 基础设施层 — 与 orchestrator infrastructure 对齐
//!
//! 持久化（persistence）、协议（protocol）、传输（transport）、平台端口与适配（platform）、
//! 与 IO 相关的工具（util：后台任务、路径、原子文件、令牌）、wire 与领域的转换（wire）统一归属本层。

pub mod persistence;
pub mod platform;
pub mod protocol;
pub mod transport;
pub mod util;
pub(crate) mod wire;

// 常用类型统一导出，便于上层通过 infrastructure::* 使用
pub use crate::domain::{ConversationStore, MessageStore, SyncCursorStore};
pub use persistence::{
    LayeredPendingSendStore, MemoryPendingSendStore, MemoryUserProfileStore, StoreProvider,
};
pub use protocol::{Codec, PacketSender, ProtobufCodec};
pub use transport::{HttpClient, SocketHandler, SocketTransport};
