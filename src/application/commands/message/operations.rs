use std::sync::Arc;

use crate::application::commands::session::SessionOperation;
use crate::application::commands::{MessageMutationUseCase, MessageSendUseCase, SendMedia};
use crate::domain::UploadProgressCallback;
use crate::domain::content::port::ContentEncoder;
use crate::domain::conversation::port::{ReadReceiptMembersPage, ReadReceiptMembersRequest};
use crate::domain::message::model::{IMMessage, MarkType, OpenedMessage, SendAck};
use crate::error::{CoreSdkError, ErrorCode, Result};

pub use crate::domain::content::model::draft::EditRichDocRequest;

#[derive(Clone)]
pub(crate) struct MessageCommands {
    send_use_case: Arc<MessageSendUseCase>,
    mutation_use_case: Arc<MessageMutationUseCase>,
    session_guard: SessionOperation,
    read_receipts: Option<Arc<dyn crate::domain::conversation::port::ReadReceiptView>>,
    encode_content: ContentEncoder,
}

impl MessageCommands {
    pub(crate) fn new(
        send_use_case: Arc<MessageSendUseCase>,
        mutation_use_case: Arc<MessageMutationUseCase>,
        session_guard: SessionOperation,
        encode_content: ContentEncoder,
    ) -> Self {
        Self {
            send_use_case,
            mutation_use_case,
            session_guard,
            read_receipts: None,
            encode_content,
        }
    }

    pub(crate) fn with_session(mut self, session: SessionOperation) -> Self {
        self.session_guard = session;
        self
    }

    /// Enables [`Self::read_receipt_members`] (the group read receipt sheet).
    pub(crate) fn with_read_receipts(
        mut self,
        read_receipts: Arc<dyn crate::domain::conversation::port::ReadReceiptView>,
    ) -> Self {
        self.read_receipts = Some(read_receipts);
        self
    }

    pub(crate) async fn read_receipt_members(
        &self,
        request: impl FnOnce() -> Result<ReadReceiptMembersRequest>,
    ) -> Result<ReadReceiptMembersPage> {
        self.session_guard
            .run(async {
                let read_receipts = self.read_receipts.as_ref().ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::OperationNotSupported,
                        "sdk.read_receipt.unavailable",
                    )
                })?;
                read_receipts.members(request()?).await
            })
            .await
    }

    pub(crate) async fn current_user_id(&self) -> Result<String> {
        self.session_guard
            .run(self.send_use_case.current_user_id())
            .await
    }

    /// 返回表示消息与待发队列已在本机提交（`result` 为空）。本地媒体的上传意图与消息一起入队。
    /// 连接就绪后先上传，再用同一个消息 ID 发送。进度、结果与失败（`SendFailed`）经事件下发。
    /// 服务端确认使用 [`Self::await_confirmation`]，或订阅 `SendAck` / `SendFailed`。
    pub(crate) async fn send(&self, message: IMMessage) -> Result<SendAck> {
        self.submit(message, SendMedia::UploadIfNeeded(None)).await
    }

    /// Native compositions can fence the build/send boundary against account
    /// switches. The API holds the session's own current-user store; a retired
    /// API cannot become the next session's sender.
    pub(crate) async fn send_bound(
        &self,
        message: IMMessage,
        expected_user_id: Option<&str>,
    ) -> Result<SendAck> {
        if expected_user_id.is_some_and(|expected| expected.is_empty()) {
            return Err(crate::domain::classified_send_error(
                CoreSdkError::localized(ErrorCode::NotConnected, "sdk.message.session_changed"),
            ));
        }
        if let Some(expected) = expected_user_id {
            let actual = self
                .current_user_id()
                .await
                .map_err(crate::domain::classified_send_error)?;
            if actual != expected {
                return Err(crate::domain::classified_send_error(
                    CoreSdkError::localized(ErrorCode::NotConnected, "sdk.message.session_changed"),
                ));
            }
        }
        self.send(message).await
    }

    /// 带上传进度回调的发送：检测到本地媒体路径时，回调会上报上传阶段与字节进度。
    pub(crate) async fn send_with_media_progress(
        &self,
        message: IMMessage,
        on_progress: Option<UploadProgressCallback>,
    ) -> Result<SendAck> {
        self.submit(
            message,
            SendMedia::UploadIfNeeded(self.session_guard.guard_callback(on_progress)),
        )
        .await
    }

    /// 原样发送：不做 OSS 上传预处理。
    pub(crate) async fn send_no_oss(&self, message: IMMessage) -> Result<SendAck> {
        self.submit(message, SendMedia::Ready).await
    }

    async fn submit(&self, message: IMMessage, media: SendMedia) -> Result<SendAck> {
        self.session_guard
            .run(self.send_use_case.submit(message.into(), media))
            .await
            .map(SendAck::from)
            .map_err(crate::domain::classified_send_error)
    }

    /// 撤回消息。message_id 为 client_msg_id。
    pub(crate) async fn recall(&self, message_id: &str) -> Result<()> {
        self.session_guard
            .run(async {
                if self.send_use_case.cancel_upload(message_id).await? {
                    // The server has never seen this upload. Only its local row can be removed.
                    return self
                        .mutation_use_case
                        .delete_for_self(message_id, None)
                        .await;
                }
                self.mutation_use_case.recall(message_id).await
            })
            .await
    }

    /// 编辑消息内容。message_id 为 client_msg_id。
    pub(crate) async fn edit(
        &self,
        conversation_id: &str,
        message_id: &str,
        new_content: Vec<u8>,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.mutation_use_case
                    .edit(conversation_id, message_id, new_content)
                    .await
            })
            .await
    }

    /// 按 message_id（client_msg_id）编辑为纯文本。
    pub(crate) async fn edit_text_by_message_id(&self, message_id: &str, text: &str) -> Result<()> {
        self.session_guard
            .run(async {
                let (conversation_id, _) = self
                    .mutation_use_case
                    .resolve_message_id(message_id)
                    .await?;
                let content = (self.encode_content.text)(text);
                self.mutation_use_case
                    .edit(&conversation_id, message_id, content)
                    .await
            })
            .await
    }

    /// 按 message_id 编辑为 Rich Doc。
    pub(crate) async fn edit_rich_doc_by_message_id(
        &self,
        request: EditRichDocRequest,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                let (conversation_id, _) = self
                    .mutation_use_case
                    .resolve_message_id(&request.message_id)
                    .await?;
                let (message_id, content) = request.into_parts();
                let content = (self.encode_content.rich_doc)(content)?;
                self.mutation_use_case
                    .edit(&conversation_id, &message_id, content)
                    .await
            })
            .await
    }

    /// 删除消息。message_id 为 client_msg_id。
    pub(crate) async fn delete(&self, message_id: &str) -> Result<()> {
        self.delete_for_self(message_id, None).await
    }

    /// 仅删除自己可见（多端同步）。
    pub(crate) async fn delete_for_self(
        &self,
        message_id: &str,
        reason: Option<String>,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.send_use_case.cancel_upload(message_id).await?;
                self.mutation_use_case
                    .delete_for_self(message_id, reason)
                    .await
            })
            .await
    }

    /// 删除所有人可见（仅发送者）。
    pub(crate) async fn delete_for_everyone(
        &self,
        message_id: &str,
        reason: Option<String>,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.send_use_case.cancel_upload(message_id).await?;
                self.mutation_use_case
                    .delete_for_everyone(message_id, reason)
                    .await
            })
            .await
    }

    /// 标记单条消息已读并触发阅后即焚。message_id 为 client_msg_id 或 server_msg_id。
    pub(crate) async fn mark_read_and_burn(&self, message_id: &str) -> Result<OpenedMessage> {
        self.session_guard
            .run_with_user(|owner| async move {
                self.mutation_use_case
                    .mark_read_and_burn(message_id, owner.as_deref())
                    .await
            })
            .await
    }

    pub(crate) async fn typing(&self, conversation_id: &str, typing: bool) -> Result<()> {
        self.session_guard
            .run(async { self.mutation_use_case.typing(conversation_id, typing).await })
            .await
    }

    /// 按 message_id（client_msg_id）添加反应。
    pub(crate) async fn add_reaction(&self, message_id: &str, emoji: &str) -> Result<()> {
        self.session_guard
            .run(async { self.mutation_use_case.add_reaction(message_id, emoji).await })
            .await
    }

    /// 按 message_id（client_msg_id）移除反应。
    pub(crate) async fn remove_reaction(&self, message_id: &str, emoji: &str) -> Result<()> {
        self.session_guard
            .run(async {
                self.mutation_use_case
                    .remove_reaction(message_id, emoji)
                    .await
            })
            .await
    }

    /// 置顶消息。message_id 为 client_msg_id；scope 使用 core wire enum：0=会话可见，1=仅自己可见。
    pub(crate) async fn pin(
        &self,
        conversation_id: &str,
        message_id: &str,
        scope: i32,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.mutation_use_case
                    .pin(conversation_id, message_id, scope)
                    .await
            })
            .await
    }

    /// 取消置顶。message_id 为 client_msg_id；scope 使用 core wire enum：0=会话可见，1=仅自己可见。
    pub(crate) async fn unpin(
        &self,
        conversation_id: &str,
        message_id: &str,
        scope: i32,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.mutation_use_case
                    .unpin(conversation_id, message_id, scope)
                    .await
            })
            .await
    }

    /// 按 message_id（client_msg_id）置顶。
    pub(crate) async fn pin_by_message_id(&self, message_id: &str, scope: i32) -> Result<()> {
        self.session_guard
            .run(async {
                let (conversation_id, _) = self
                    .mutation_use_case
                    .resolve_message_id(message_id)
                    .await?;
                self.pin(&conversation_id, message_id, scope).await
            })
            .await
    }

    /// 按 message_id（client_msg_id）取消置顶。
    pub(crate) async fn unpin_by_message_id(&self, message_id: &str, scope: i32) -> Result<()> {
        self.session_guard
            .run(async {
                let (conversation_id, _) = self
                    .mutation_use_case
                    .resolve_message_id(message_id)
                    .await?;
                self.unpin(&conversation_id, message_id, scope).await
            })
            .await
    }

    /// 标记消息。message_id 为 client_msg_id。
    pub(crate) async fn mark(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.mutation_use_case
                    .mark(conversation_id, message_id, mark_type, "")
                    .await
            })
            .await
    }

    /// 带颜色的标记。message_id 为 client_msg_id。
    pub(crate) async fn mark_with_color(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
        color: &str,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.mutation_use_case
                    .mark(conversation_id, message_id, mark_type, color)
                    .await
            })
            .await
    }

    /// 取消标记。message_id 为 client_msg_id。
    pub(crate) async fn unmark(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                self.mutation_use_case
                    .unmark(conversation_id, message_id, mark_type)
                    .await
            })
            .await
    }

    /// 按 message_id（client_msg_id）标记。
    pub(crate) async fn mark_by_message_id(
        &self,
        message_id: &str,
        mark_type: MarkType,
        color: &str,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                let (conversation_id, _) = self
                    .mutation_use_case
                    .resolve_message_id(message_id)
                    .await?;
                self.mutation_use_case
                    .mark(&conversation_id, message_id, mark_type, color)
                    .await
            })
            .await
    }

    /// 按 message_id（client_msg_id）取消标记。
    pub(crate) async fn unmark_by_message_id(
        &self,
        message_id: &str,
        mark_type: MarkType,
    ) -> Result<()> {
        self.session_guard
            .run(async {
                let (conversation_id, _) = self
                    .mutation_use_case
                    .resolve_message_id(message_id)
                    .await?;
                self.mutation_use_case
                    .unmark(&conversation_id, message_id, mark_type)
                    .await
            })
            .await
    }

    /// 等待 `send` 已在本机入队的消息得到服务端持久确认或终态失败。超时返回
    /// `OperationTimeout`，消息仍留在队列中继续重试。
    pub(crate) async fn await_confirmation(
        &self,
        request: crate::domain::ConfirmationRequest,
    ) -> Result<crate::domain::SendConfirmation> {
        let key = &request.key;
        if [&key.conversation_id, &key.sender_id, &key.client_msg_id]
            .iter()
            .any(|id| id.trim().is_empty())
            || request.timeout_ms == 0
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete confirmation request",
            ));
        }
        let timeout = std::time::Duration::from_millis(request.timeout_ms.min(600_000));
        self.session_guard
            .run(self.send_use_case.await_confirmation(key, timeout))
            .await
    }
}
