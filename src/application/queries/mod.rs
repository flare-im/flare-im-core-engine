//! 读侧（Query）：查询参数，以及维护本地读模型的展示投影。

// 本地读模型投影：会话 / 参与者 / 用户资料的展示投影。
pub(crate) mod conversation;
pub(crate) mod message;
pub(crate) mod people;
pub(crate) mod presence;
pub(crate) mod timeline;

pub use crate::application::queries::conversation::conversation_display::{
    ConversationDisplayProjectionApplier, ConversationDisplaySnapshot, resolve_display_name,
};
pub(crate) use crate::application::queries::conversation::conversation_projection::ConversationProjectionApplier;
pub use crate::application::queries::conversation::conversation_view::ConversationViewAssembler;
pub use crate::application::queries::message::message_view::MessageViewAssembler;
pub use crate::application::queries::people::participant_display::ParticipantDisplayProjectionApplier;
pub use crate::application::queries::people::user_profile::UserProfileProjectionApplier;
pub(crate) use crate::application::queries::timeline::timeline_reader::TimelineReader;

pub use conversation::{GetConversationQuery, GetConversationsQuery};
pub use message::{GetMessagesQuery, SearchMessagesQuery};
