use std::sync::Arc;

use crate::domain::content::model::message_elem::{
    AudioInfoElem, Elem, FileElem, ImageInfoElem, VideoInfoElem,
};
use crate::domain::link::port::{Clock, timeout as with_timeout};
use crate::domain::media::MediaSource;
use crate::domain::media::port::MediaProbe;
use crate::domain::media::port::{
    EncodedImage, ImageVariants, MediaMetadata, MediaServiceAdapter, MediaTranscoder,
    ProcessedMedia, UploadInput, UploadInputKind, UploadProgressCommit, UploadProgressSink,
    UploadProgressWorker,
};
use crate::domain::message::model::{IMMessage, MessageLocalState, MessageStatus, SendAck};
use crate::domain::message::port::queue::SendStage;
use crate::domain::session::port::CurrentUser;
use crate::domain::{
    ConversationIdentityService, ConversationStore, MessageActor, MessageDraftService, MessageStore,
};
use crate::domain::{MessageKey, ReliableSendQueuePort, UploadedMedia};
use crate::domain::{UploadPhase, UploadProgress, UploadProgressCallback};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, SdkEvent};
use crate::extension::middleware::{MessageMiddlewareContext, MessageOperation, MiddlewareChain};
use base64::Engine as _;
use flare_im_core_protocol::common::ImageFormat;

pub(crate) enum SendMedia {
    Ready,
    UploadIfNeeded(Option<UploadProgressCallback>),
}

type PrepareLocalMediaPreview =
    fn(IMMessage) -> futures::future::BoxFuture<'static, Result<IMMessage>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SendDurability {
    Durable,
    Volatile,
}

#[derive(Debug)]
pub(crate) struct SendReceipt {
    pub(crate) key: MessageKey,
    pub(crate) durability: SendDurability,
}

impl From<SendReceipt> for SendAck {
    fn from(receipt: SendReceipt) -> Self {
        tracing::trace!(durability = ?receipt.durability, "outgoing message accepted locally");
        Self {
            client_msg_id: receipt.key.client_msg_id,
            conversation_id: receipt.key.conversation_id,
            ack_id: None,
            result: None,
        }
    }
}

pub struct MessageSendUseCase {
    clock: &'static dyn Clock,
    new_client_id: fn() -> String,
    progress_worker: Arc<dyn UploadProgressWorker>,
    prepare_media_preview: PrepareLocalMediaPreview,
    store: Arc<dyn MessageStore>,
    conversation_store: Arc<dyn ConversationStore>,
    chain: Arc<MiddlewareChain>,
    current_user_id: Arc<dyn CurrentUser>,
    outbox: Option<(Arc<dyn ReliableSendQueuePort>, SendDurability)>,
    media_service: Arc<dyn MediaServiceAdapter>,
    /// Makes the thumbnail and compressed picture a send uploads; without one pictures go as is.
    transcoder: Option<Arc<dyn MediaTranscoder>>,
    bus: EventBus,
    draft_service: MessageDraftService,
    validate_content: fn(&IMMessage) -> Result<()>,
}

mod command;
pub(crate) use command::SendMessageCommand;
mod confirmation;
mod prepare;
mod upload;
mod variants;

impl MessageSendUseCase {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        clock: &'static dyn Clock,
        new_client_id: fn() -> String,
        progress_worker: Arc<dyn UploadProgressWorker>,
        prepare_media_preview: PrepareLocalMediaPreview,
        validate_content: fn(&IMMessage) -> Result<()>,
        store: Arc<dyn MessageStore>,
        conversation_store: Arc<dyn ConversationStore>,
        chain: Arc<MiddlewareChain>,
        current_user_id: Arc<dyn CurrentUser>,
        outbox: Option<(Arc<dyn ReliableSendQueuePort>, SendDurability)>,
        media_service: Arc<dyn MediaServiceAdapter>,
        bus: EventBus,
    ) -> Self {
        Self {
            clock,
            new_client_id,
            progress_worker,
            prepare_media_preview,
            store,
            conversation_store,
            chain,
            current_user_id,
            outbox,
            media_service,
            transcoder: None,
            bus,
            draft_service: MessageDraftService,
            validate_content,
        }
    }

    /// The platform's picture transcoder; without one pictures go as picked, with no variants.
    pub(crate) fn with_transcoder(mut self, transcoder: Option<Arc<dyn MediaTranscoder>>) -> Self {
        self.transcoder = transcoder;
        self
    }

    pub async fn current_user_id(&self) -> Result<String> {
        let uid = self.current_user_id.current_user_id().await;
        if uid.is_empty() {
            return Err(CoreSdkError::localized(ErrorCode::NotConnected, "未连接"));
        }
        Ok(uid)
    }

    async fn actor(&self) -> Result<MessageActor> {
        MessageActor::require(self.current_user_id().await?)
    }

    pub(crate) async fn submit(
        &self,
        command: SendMessageCommand,
        media: SendMedia,
    ) -> Result<SendReceipt> {
        let (queue, durability) = self.outbox.as_ref().ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::ConfigurationError, "missing account outbox")
        })?;
        let mut message = self.prepare_outbound_identity(command.into()).await?;
        if message.retention_policy.is_some() {
            prepare::prepare_after_read(&mut message)?;
        }
        if let SendMedia::UploadIfNeeded(on_progress) = media
            && !message.local_state.pending_uploads.is_empty()
        {
            return self
                .stage_upload(message, on_progress, queue.as_ref(), *durability)
                .await;
        }
        self.enqueue(message, queue.as_ref(), *durability, SendStage::Ready)
            .await
    }

    pub(crate) async fn cancel_upload(&self, id: &str) -> Result<bool> {
        match &self.outbox {
            Some((queue, _)) => queue.cancel_upload(id).await,
            None => Ok(false),
        }
    }

    async fn enqueue(
        &self,
        mut message: IMMessage,
        queue: &dyn ReliableSendQueuePort,
        durability: SendDurability,
        stage: SendStage,
    ) -> Result<SendReceipt> {
        message.materialize_encoded_content_from_elem();
        (self.validate_content)(&message)?;
        let ctx = MessageMiddlewareContext::new(MessageOperation::ReliableQueueEnqueue);
        let protected = message.after_read();
        let key = message.message_key().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "incomplete outgoing message key",
            )
        })?;
        if let Err(error) = self.chain.before_send(self.clock, &mut message, &ctx).await {
            self.chain
                .notify_send_error(self.clock, &message, &error, &ctx)
                .await;
            return Err(error);
        }
        if message.conversation_id != key.conversation_id
            || message.sender_id != key.sender_id
            || message.client_msg_id != key.client_msg_id
            || protected != message.after_read()
        {
            let error = CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "message interceptor changed outgoing message identity or retention",
            );
            self.chain
                .notify_send_error(self.clock, &message, &error, &ctx)
                .await;
            return Err(error);
        }
        message.materialize_encoded_content_from_elem();
        if self.chain.has_message_interceptors() {
            if let Err(error) = queue.enqueue(message.clone(), stage).await {
                self.chain
                    .notify_send_error(self.clock, &message, &error, &ctx)
                    .await;
                return Err(error);
            }
            self.chain
                .after_send(self.clock, &message, None, &ctx)
                .await;
        } else {
            queue.enqueue(message, stage).await?;
        }
        Ok(SendReceipt { key, durability })
    }
}

mod local_projection;
use local_projection::{
    image_group_progress, part_progress, persist_local_message_update, upload_progress_percent,
};
mod local_media;
pub(crate) use local_media::attach_local_media_preview;
use local_media::{
    attach_audio_preview, attach_image_preview, attach_video_preview, fill_local_duration,
    fill_local_facts, local_container_duration_ms, local_preview_locator, mime_type_for_name,
};
mod media_upload;
use media_upload::{
    decode_data_media_source, default_file_name_for_mime, hex_value, image_info_upload_input,
    pending_input, percent_decode, processed_media_from_source, same_media_source, upload_input,
    uploaded_image, uploaded_media_display_url, uploaded_media_to_audio_descriptor,
    uploaded_media_to_image_descriptor, uploaded_media_to_video_descriptor,
};

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/message/send/tests.rs"]
mod tests;
