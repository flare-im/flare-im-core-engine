//! Application-side transport contract for read receipts.
use async_trait::async_trait;

use crate::domain::MessageReadSummary;
use crate::error::Result;

/// Core 的一页摘要。`summaries` 只含本会话、调用者本人发出、未撤回或删除的消息。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SummaryPage {
    pub available: bool,
    pub summaries: Vec<(String, MessageReadSummary)>,
}

/// 名单里的哪一侧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageReaderState {
    Read,
    Unread,
}
impl MessageReaderState {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Unread => "unread",
        }
    }
}

/// 名单查询（绑定入参）。
#[derive(Debug, Clone)]
pub struct ReadReceiptMembersRequest {
    pub conversation_id: String,
    pub server_msg_id: String,
    pub state: MessageReaderState,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

/// 名单的一页（绑定出参）：按 user_id 升序，`nextCursor` 在 `hasMore` 时给出。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadReceiptMembersPage {
    pub conversation_id: String,
    pub server_msg_id: String,
    /// false：非群聊或超大群，名单不可用（`userIds` 为空）。
    pub available: bool,
    pub summary: Option<MessageReadSummary>,
    pub user_ids: Vec<String>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// 访问 Core 已读摘要与名单的传输。
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub(crate) trait ReadReceiptTransport: Send + Sync {
    async fn summaries(
        &self,
        conversation_id: &str,
        server_msg_ids: &[String],
    ) -> Result<SummaryPage>;
    async fn members(&self, request: &ReadReceiptMembersRequest) -> Result<ReadReceiptMembersPage>;
}

/// Read-side access to summaries already cached by the session and member pages from Core.
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
pub(crate) trait ReadReceiptView: Send + Sync {
    async fn decorate(&self, messages: &mut [crate::domain::IMMessage]);
    async fn members(&self, request: ReadReceiptMembersRequest) -> Result<ReadReceiptMembersPage>;
}

pub(crate) type ClearLocalHistory = for<'a> fn(
    &'a crate::domain::transaction::StorePorts,
    &'a dyn crate::domain::link::port::Clock,
    &'a str,
    &'a str,
    crate::domain::conversation::model::LocalConversationVisibility,
) -> std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<
                    Option<crate::domain::conversation::model::LocalConversationClearResult>,
                >,
            > + Send
            + 'a,
    >,
>;
