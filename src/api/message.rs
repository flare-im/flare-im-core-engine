use std::sync::Arc;

use super::content::BuiltContent;
use crate::application::commands::message::operations::MessageCommands;
use crate::application::queries::message::message_view::MessageQueries;
use crate::domain::message::model::{IMMessage, MarkType, OpenedMessage, SendAck};
use crate::domain::timeline::model::ReadResult;
use crate::domain::{MessageSearchQuery, UploadProgressCallback};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::session::{AccountSnapshot, MessageDraft};

use super::IMClient;
pub use crate::application::commands::message::draft::{
    CreateLocationRequest, CreateRichDocRequest, CreateStickerRequest,
};
pub use crate::application::commands::message::operations::EditRichDocRequest;

#[derive(Clone)]
pub struct MessageApi {
    commands: MessageCommands,
    queries: MessageQueries,
    draft: Arc<MessageDraft>,
}

impl MessageApi {
    pub(crate) fn from_snapshot(snapshot: &AccountSnapshot) -> Self {
        Self {
            commands: snapshot.message_commands.clone(),
            queries: snapshot.message_queries.clone(),
            draft: snapshot.message_build.clone(),
        }
    }

    /// Sends picked messages to each target as a merged record or individual messages.
    /// Any refused source prevents sending. A retry passes back `deliveredKeys`
    /// from the prior response to skip records already submitted.
    pub async fn forward(
        &self,
        request: crate::domain::message::ForwardMessagesRequest,
    ) -> Result<crate::domain::message::ForwardMessagesResponse> {
        self.commands
            .forward(request, &self.draft, &self.queries)
            .await
    }

    /// Pages either column of the viewer's own message (default 50, limit 200).
    /// Another sender's unread column requires an explicit server grant.
    /// Missing, hidden and unauthorized messages all return `NOT_FOUND`.
    pub async fn read_receipt_members(
        &self,
        request: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let page = self
            .commands
            .read_receipt_members(|| {
                crate::domain::content::policy::json::from_value(request).map_err(|_| {
                    CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        "sdk.read_receipt.invalid_request",
                    )
                })
            })
            .await?;
        serde_json::to_value(page).map_err(|error| CoreSdkError::system(error.to_string()))
    }

    pub async fn current_user_id(&self) -> Result<String> {
        self.commands.current_user_id().await
    }

    /// 默认发送：若检测到本地媒体路径则先上传 OSS，再发送消息。
    ///
    /// 返回表示消息与待发队列已在本机提交（`result` 为空）。带本地媒体时返回只表示「上传中」的消息
    /// 已在本机落库：上传和入队在会话后台任务里继续，进度、结果与失败（`SendFailed`）经事件下发。
    /// 服务端确认使用 [`Self::await_confirmation`]，或订阅 `SendAck` / `SendFailed`。
    pub async fn send(&self, message: IMMessage) -> Result<SendAck> {
        self.commands.send(message).await
    }

    /// Native compositions can fence the build/send boundary against account
    /// switches. The API holds the session's own current-user store; a retired
    /// API cannot become the next session's sender.
    pub async fn send_bound(
        &self,
        message: IMMessage,
        expected_user_id: Option<&str>,
    ) -> Result<SendAck> {
        self.commands.send_bound(message, expected_user_id).await
    }

    /// 带上传进度回调的发送：检测到本地媒体路径时，回调会上报上传阶段与字节进度。
    pub async fn send_with_media_progress(
        &self,
        message: IMMessage,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<SendAck> {
        self.commands
            .send_with_media_progress(message, on_progress)
            .await
    }

    pub async fn send_no_oss(&self, message: IMMessage) -> Result<SendAck> {
        self.commands.send_no_oss(message).await
    }

    /// 撤回消息。message_id 为 client_msg_id。
    pub async fn recall(&self, message_id: &str) -> Result<()> {
        self.commands.recall(message_id).await
    }

    /// 编辑消息内容。message_id 为 client_msg_id。
    pub async fn edit(
        &self,
        conversation_id: &str,
        message_id: &str,
        new_content: Vec<u8>,
    ) -> Result<()> {
        self.commands
            .edit(conversation_id, message_id, new_content)
            .await
    }

    pub async fn edit_content(
        &self,
        conversation_id: &str,
        message_id: &str,
        content: BuiltContent,
    ) -> Result<()> {
        self.commands
            .edit(conversation_id, message_id, content.encode())
            .await
    }

    /// 等待 `send` 已在本机入队的消息得到服务端持久确认或终态失败。超时返回
    /// `OperationTimeout`，消息仍留在队列中继续重试。
    pub async fn await_confirmation(
        &self,
        request: crate::domain::ConfirmationRequest,
    ) -> Result<crate::domain::SendConfirmation> {
        self.commands.await_confirmation(request).await
    }

    /// 按 message_id（client_msg_id）编辑为纯文本。
    pub async fn edit_text_by_message_id(&self, message_id: &str, text: &str) -> Result<()> {
        self.commands
            .edit_text_by_message_id(message_id, text)
            .await
    }

    pub async fn edit_rich_doc_by_message_id(&self, request: EditRichDocRequest) -> Result<()> {
        self.commands.edit_rich_doc_by_message_id(request).await
    }

    /// 删除消息。message_id 为 client_msg_id。
    pub async fn delete(&self, message_id: &str) -> Result<()> {
        self.commands.delete(message_id).await
    }

    /// 仅删除自己可见（多端同步）。
    pub async fn delete_for_self(&self, message_id: &str, reason: Option<String>) -> Result<()> {
        self.commands.delete_for_self(message_id, reason).await
    }

    /// 删除所有人可见（仅发送者）。
    pub async fn delete_for_everyone(
        &self,
        message_id: &str,
        reason: Option<String>,
    ) -> Result<()> {
        self.commands.delete_for_everyone(message_id, reason).await
    }

    /// Atomically consume the recipient's first view. The returned body is for one
    /// presentation only. Clear it on close or after `remaining_ms`, whichever comes first.
    /// Ordinary messages only send a read receipt and never return content.
    pub async fn mark_read_and_burn(&self, message_id: &str) -> Result<OpenedMessage> {
        self.commands.mark_read_and_burn(message_id).await
    }

    pub async fn typing(&self, conversation_id: &str, typing: bool) -> Result<()> {
        self.commands.typing(conversation_id, typing).await
    }

    /// 按 message_id（client_msg_id）添加反应。
    pub async fn add_reaction(&self, message_id: &str, emoji: &str) -> Result<()> {
        self.commands.add_reaction(message_id, emoji).await
    }

    /// 按 message_id（client_msg_id）移除反应。
    pub async fn remove_reaction(&self, message_id: &str, emoji: &str) -> Result<()> {
        self.commands.remove_reaction(message_id, emoji).await
    }

    /// 置顶消息。message_id 为 client_msg_id；scope 使用 core wire enum：0=会话可见，1=仅自己可见。
    pub async fn pin(&self, conversation_id: &str, message_id: &str, scope: i32) -> Result<()> {
        self.commands.pin(conversation_id, message_id, scope).await
    }

    /// 取消置顶。message_id 为 client_msg_id；scope 使用 core wire enum：0=会话可见，1=仅自己可见。
    pub async fn unpin(&self, conversation_id: &str, message_id: &str, scope: i32) -> Result<()> {
        self.commands
            .unpin(conversation_id, message_id, scope)
            .await
    }

    /// 按 message_id（client_msg_id）置顶。
    pub async fn pin_by_message_id(&self, message_id: &str, scope: i32) -> Result<()> {
        self.commands.pin_by_message_id(message_id, scope).await
    }

    /// 按 message_id（client_msg_id）取消置顶。
    pub async fn unpin_by_message_id(&self, message_id: &str, scope: i32) -> Result<()> {
        self.commands.unpin_by_message_id(message_id, scope).await
    }

    /// 标记消息。message_id 为 client_msg_id。
    pub async fn mark(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
    ) -> Result<()> {
        self.commands
            .mark(conversation_id, message_id, mark_type)
            .await
    }

    /// 带颜色的标记。message_id 为 client_msg_id。
    pub async fn mark_with_color(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
        color: &str,
    ) -> Result<()> {
        self.commands
            .mark_with_color(conversation_id, message_id, mark_type, color)
            .await
    }

    /// 取消标记。message_id 为 client_msg_id。
    pub async fn unmark(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
    ) -> Result<()> {
        self.commands
            .unmark(conversation_id, message_id, mark_type)
            .await
    }

    /// 按 message_id（client_msg_id）标记。
    pub async fn mark_by_message_id(
        &self,
        message_id: &str,
        mark_type: MarkType,
        color: &str,
    ) -> Result<()> {
        self.commands
            .mark_by_message_id(message_id, mark_type, color)
            .await
    }

    /// 按 message_id（client_msg_id）取消标记。
    pub async fn unmark_by_message_id(&self, message_id: &str, mark_type: MarkType) -> Result<()> {
        self.commands
            .unmark_by_message_id(message_id, mark_type)
            .await
    }

    /// 返回消息当前的可用动作。多选、发送、置顶和连接状态由调用方提供。
    pub async fn action_availability(
        &self,
        message_id: &str,
        multi_select_mode: bool,
        is_pending: bool,
        is_failed: bool,
        is_pinned: bool,
        is_connected: bool,
    ) -> Result<crate::domain::message::policy::actions::MessageActionAvailability> {
        self.queries
            .action_availability(
                message_id,
                multi_select_mode,
                is_pending,
                is_failed,
                is_pinned,
                is_connected,
            )
            .await
    }

    pub async fn get(&self, message_id: &str) -> Result<ReadResult<Option<IMMessage>>> {
        self.queries.get(message_id).await
    }

    pub async fn get_by_key(
        &self,
        key: crate::domain::MessageKey,
    ) -> Result<ReadResult<Option<IMMessage>>> {
        self.queries.get_by_key(key).await
    }

    pub async fn get_raw(&self, message_id: &str) -> Result<ReadResult<Option<IMMessage>>> {
        self.queries.get_raw(message_id).await
    }

    /// `before_seq == 0`：会话首屏（本地最新一页）；否则 `seq < before_seq` 分页更早消息。
    pub async fn list(
        &self,
        conversation_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<ReadResult<Vec<IMMessage>>> {
        self.queries.list(conversation_id, before_seq, limit).await
    }

    /// Searches the local index and includes the checkpoint of an explicitly scoped conversation.
    pub async fn search_by_query(
        &self,
        query: MessageSearchQuery,
    ) -> Result<ReadResult<Vec<IMMessage>>> {
        self.queries.search_by_query(&query).await
    }
}

impl IMClient {
    pub fn message(&self) -> Result<MessageApi> {
        Ok(MessageApi::from_snapshot(
            self.runtime.connected_apis_sync()?.as_ref(),
        ))
    }

    pub async fn message_async(&self) -> Result<MessageApi> {
        Ok(MessageApi::from_snapshot(
            self.runtime.read_assembled_apis().await?.as_ref(),
        ))
    }

    /// 设置会话输入状态（typing/not typing）。
    pub async fn set_conversation_input_state(
        &self,
        conversation_id: &str,
        is_typing: bool,
    ) -> Result<()> {
        self.runtime
            .set_conversation_input_state(conversation_id, is_typing)
            .await
    }
}
