//! A connected queue for send-use-case tests. Only messages ready for transport are captured.

use std::sync::{Arc, Mutex, Weak};

use async_trait::async_trait;

use super::super::{MessageSendUseCase, SendStage, persist_local_message_update};
use crate::domain::message::model::SendAck;
use crate::domain::{
    ConversationIdentityService, IMMessage, MessageDeliveryService, ReliableSendQueuePort,
    SendFailure,
};
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{MessageEvent, SdkEvent};

#[derive(Default)]
pub(super) struct JoinedTasks(Mutex<Vec<tokio::task::JoinHandle<()>>>);

impl JoinedTasks {
    pub(super) async fn settle(&self) {
        let running = std::mem::take(&mut *self.0.lock().unwrap());
        for task in running {
            task.await.expect("send task");
        }
    }
}

#[derive(Default)]
pub(super) struct CapturingReliableQueue {
    sender: Mutex<Weak<MessageSendUseCase>>,
    enqueued: Mutex<Vec<IMMessage>>,
    pub(super) tasks: Arc<JoinedTasks>,
}

impl CapturingReliableQueue {
    pub(super) fn bind(&self, sender: Weak<MessageSendUseCase>) {
        *self.sender.lock().unwrap() = sender;
    }

    pub(super) async fn enqueued(&self) -> Vec<IMMessage> {
        self.enqueued.lock().unwrap().clone()
    }

    async fn project(send: &MessageSendUseCase, message: &IMMessage) -> Result<()> {
        let conversations = &send.conversation_store;
        if conversations.get(&message.conversation_id).await?.is_none()
            && let Some(conversation) = ConversationIdentityService::outgoing_conversation(message)
        {
            conversations.save_batch(&[conversation]).await?;
        }
        persist_local_message_update(&send.store, conversations, &send.bus, message).await
    }
}

#[async_trait]
impl ReliableSendQueuePort for CapturingReliableQueue {
    async fn enqueue(&self, message: IMMessage, stage: SendStage) -> Result<()> {
        let send = self
            .sender
            .lock()
            .unwrap()
            .upgrade()
            .expect("bound send use case");
        if !matches!(stage, SendStage::Ready) {
            Self::project(&send, &message).await?;
        }
        if let SendStage::Upload(progress) = stage {
            let commit = send.upload_progress_commit(message.message_key().unwrap());
            let job = tokio::spawn(async move {
                let at = message.timeline_sort_ts();
                if let Err(error) = send
                    .resume_upload(message.clone(), at, progress, commit)
                    .await
                {
                    let failed = MessageDeliveryService::mark_failed(&message);
                    Self::project(&send, &failed).await.unwrap();
                    send.bus.emit(SdkEvent::Message(MessageEvent::SendFailed {
                        client_msg_id: message.client_msg_id,
                        reason: error.to_string(),
                        error: SendFailure::from_error(&error),
                    }));
                }
            });
            self.tasks.0.lock().unwrap().push(job);
        } else {
            self.enqueued.lock().unwrap().push(message);
        }
        Ok(())
    }

    async fn cancel_upload(&self, _client_msg_id: &str) -> Result<bool> {
        unreachable!("cancellation runs against the real queue")
    }

    async fn on_ack(&self, _ack: SendAck) -> Result<()> {
        Ok(())
    }

    async fn reset_pending_on_login(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
}
