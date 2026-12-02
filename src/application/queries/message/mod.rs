pub(crate) mod message_view;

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

pub(crate) mod actions;
