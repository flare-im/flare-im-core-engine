pub(crate) mod conversation_view;

/// 会话列表查询
#[derive(Clone, Copy)]
pub struct GetConversationsQuery;

/// 单条会话查询
#[derive(Clone)]
pub struct GetConversationQuery {
    pub conversation_id: String,
}

pub(crate) mod reads;
