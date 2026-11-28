//! 会话 ID（CID）生成与校验 — 统一委托 [flare_im_transport::conversation]
//!
//! 与 Flare-Core、服务端、网关使用同一套 CID 规则，保证多端确定性一致。
//! 上层应通过本模块或 [ConversationApi] 的 `single_chat_id` / `group_id` 等方法创建会话 ID，
//! 不要自行拼接或使用非标准格式。
//!
//! # 示例
//!
//! ```
//! use flare_im_core_engine::spi as id;
//!
//! let cid = id::generate_single_chat_conversation_id("user_a", "user_b");
//! assert!(cid.starts_with("1A"));
//! assert_eq!(
//!     id::generate_single_chat_conversation_id("user_b", "user_a"),
//!     cid
//! );
//! ```

pub use flare_im_transport::conversation::{
    ConversationType as CidConversationType, extract_conversation_type,
    generate_ai_conversation_id, generate_broadcast_conversation_id,
    generate_channel_conversation_id, generate_customer_conversation_id,
    generate_group_conversation_id, generate_single_chat_conversation_id,
    generate_system_conversation_id, generate_temp_conversation_id, is_group_chat_conversation,
    is_single_chat_conversation, validate_conversation_id,
};

/// 会话 ID（与 flare-im-transport CID 规则一致）
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConversationId(pub String);

impl ConversationId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ConversationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<String> for ConversationId {
    fn from(s: String) -> Self {
        ConversationId(s)
    }
}

impl From<&str> for ConversationId {
    fn from(s: &str) -> Self {
        ConversationId(s.to_string())
    }
}
