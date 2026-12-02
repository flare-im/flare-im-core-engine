//! 读侧（Query）：查询参数，以及维护本地读模型的展示投影。

// 本地读模型投影：会话 / 参与者 / 用户资料的展示投影。
pub(crate) mod conversation;
pub(crate) mod message;
pub(crate) mod people;
pub(crate) mod presence;
pub(crate) mod timeline;

pub use crate::application::queries::conversation::conversation_view::ConversationViewAssembler;
pub use crate::application::queries::message::message_view::MessageViewAssembler;
pub(crate) use crate::application::queries::timeline::timeline_reader::TimelineReader;

pub use conversation::{GetConversationQuery, GetConversationsQuery};
pub use message::{GetMessagesQuery, SearchMessagesQuery};

pub(crate) mod media;
