//! 读侧（Query）：查询参数，以及维护本地读模型的展示投影。

/// 会话列表查询
#[derive(Clone, Copy)]
pub struct GetConversationsQuery;

/// 单条会话查询
#[derive(Clone)]
pub struct GetConversationQuery {
    pub conversation_id: String,
}

/// 会话消息列表查询
#[derive(Clone)]
pub struct GetMessagesQuery {
    pub conversation_id: String,
    pub before_seq: u64,
    pub limit: u32,
}

/// 消息搜索查询
#[derive(Clone)]
pub struct SearchMessagesQuery {
    pub keyword: String,
    pub limit: u32,
}

// 本地读模型投影：会话 / 参与者 / 用户资料的展示投影。
pub mod conversation_display;
pub(crate) mod conversation_projection;
pub(crate) mod conversation_view;
pub(crate) mod message_view;
pub(crate) mod names;
pub mod participant_display;
pub(crate) mod presence;
pub(crate) mod timeline_reader;
pub mod timeline_view_state;
pub(crate) mod timeline_window;
pub mod user_profile;
pub(crate) mod view_refresh;

pub use conversation_display::{
    ConversationDisplayProjectionApplier, ConversationDisplaySnapshot, resolve_display_name,
};
pub(crate) use conversation_projection::ConversationProjectionApplier;
pub use conversation_view::ConversationViewAssembler;
pub use message_view::MessageViewAssembler;
pub use participant_display::ParticipantDisplayProjectionApplier;
pub(crate) use timeline_reader::TimelineReader;
pub use user_profile::UserProfileProjectionApplier;

pub mod profile_center;
