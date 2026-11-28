use crate::domain::message::model::IMMessage;
use crate::domain::{MessageKey, ReliableSendQueuePort};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::middleware::{MessageMiddlewareContext, MessageOperation, MiddlewareChain};

pub struct SendMessageCommand {
    pub message: IMMessage,
}

impl SendMessageCommand {
    pub fn new(message: IMMessage) -> Self {
        Self { message }
    }

    /// Return the stable message key only after local acceptance by the queue.
    pub async fn execute(
        self,
        clock: &dyn crate::domain::link::port::Clock,
        queue: &dyn ReliableSendQueuePort,
        chain: &MiddlewareChain,
    ) -> Result<MessageKey> {
        let ctx = MessageMiddlewareContext::new(MessageOperation::ReliableQueueEnqueue);
        // 消费 self：入队热路径不整体克隆（拦截器路径仍需一份 msg 供 after_send 使用）。
        let mut msg = self.message;
        let key = msg.message_key().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete outgoing message key",
            )
        })?;
        if let Err(error) = chain.before_send(clock, &mut msg, &ctx).await {
            chain.notify_send_error(clock, &msg, &error, &ctx).await;
            return Err(error);
        }
        if msg.conversation_id != key.conversation_id
            || msg.sender_id != key.sender_id
            || msg.client_msg_id != key.client_msg_id
        {
            let error = CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "message interceptor changed outgoing message identity",
            );
            chain.notify_send_error(clock, &msg, &error, &ctx).await;
            return Err(error);
        }
        msg.materialize_encoded_content_from_elem();
        if chain.has_message_interceptors() {
            if let Err(error) = queue.enqueue(msg.clone()).await {
                chain.notify_send_error(clock, &msg, &error, &ctx).await;
                return Err(error);
            }
            chain.after_send(clock, &msg, None, &ctx).await;
        } else {
            queue.enqueue(msg).await?;
        }
        Ok(key)
    }
}
