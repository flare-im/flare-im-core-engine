use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

mod conversation;
pub(crate) mod id;
pub(crate) mod identity;
pub(crate) mod read_position;
pub mod user_settings;

pub use conversation::*;

/// 会话行的未读状态：列表行的未读点、@ 标记与「需要处理」都读它，各端不再自己从
/// 未读数、@ 数和 seq 推。读取会话时由核心投影（[`Conversation::unread_state`]），不落库。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConversationUnreadState {
    pub unread_count: u32,
    pub mention_count: u32,
    /// 有人 @ 我：服务端的 `mention_me` 标记，或 @ 计数大于 0。
    pub mention_me: bool,
    pub last_read_seq: u64,
    pub max_seq: u64,
    pub has_unread: bool,
    /// 还有未读且其中有人 @ 我。
    pub needs_attention: bool,
}
