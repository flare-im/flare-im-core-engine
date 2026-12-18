use std::sync::Arc;

use crate::application::commands::session::SessionOperation;
use crate::application::queries::MessageViewAssembler;
use crate::domain::link::port::Clock;
use crate::domain::{IMMessage, MediaSavePlanResponse};
use crate::error::{CoreSdkError, Result};

#[derive(Clone)]
pub(crate) struct MediaSavePlan {
    messages: Option<Arc<MessageViewAssembler>>,
    clock: &'static dyn Clock,
    session_guard: SessionOperation,
}

impl MediaSavePlan {
    pub(crate) fn new(session_guard: SessionOperation, clock: &'static dyn Clock) -> Self {
        Self {
            messages: None,
            session_guard,
            clock,
        }
    }

    pub(crate) fn with_messages(mut self, messages: Arc<MessageViewAssembler>) -> Self {
        self.messages = Some(messages);
        self
    }

    pub(crate) fn with_session(mut self, session_guard: SessionOperation) -> Self {
        self.session_guard = session_guard;
        self
    }

    /// `media.save_plan`: what saving this message's media takes — each picture of an album (or
    /// the one `image_index` names), else its one body — as [`crate::domain::media_save_targets`]
    /// picks them. Pure rules over the stored row, so the browser asks for it too and downloads
    /// itself. Empty when the message carries nothing to save.
    pub(crate) async fn save_plan(
        &self,
        request: crate::domain::SaveMessageMediaRequest,
    ) -> Result<crate::domain::MediaSavePlanResponse> {
        let message = self.local_message(&request.message_id).await?;
        self.for_message(&message, request.image_index)
    }

    pub(crate) fn for_message(
        &self,
        message: &IMMessage,
        image_index: Option<u32>,
    ) -> Result<MediaSavePlanResponse> {
        let stamp = i64::try_from(self.clock.now_ms())
            .ok()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .ok_or_else(|| CoreSdkError::system("invalid platform time"))?
            .with_timezone(&chrono::Local)
            .format("%Y%m%d_%H%M%S")
            .to_string();
        Ok(MediaSavePlanResponse {
            items: crate::domain::media_save_targets(message.content.as_ref(), image_index, &stamp),
        })
    }

    /// `media.saved_key`: the download key the timeline checks this message's saved copy by
    /// (`media.user_download_get_saved_path`); none for an album, a voice message or a message
    /// without media.
    pub(crate) async fn saved_key(
        &self,
        request: crate::domain::MediaSavedKeyRequest,
    ) -> Result<crate::domain::MediaSavedKeyResponse> {
        let message = self.local_message(&request.message_id).await?;
        Ok(crate::domain::MediaSavedKeyResponse {
            download_key: crate::domain::media_saved_key(message.content.as_ref()),
        })
    }

    pub(crate) async fn local_message(&self, message_id: &str) -> Result<IMMessage> {
        self.find_local_message(message_id).await?.ok_or_else(|| {
            crate::error::CoreSdkError::localized(
                crate::error::ErrorCode::MessageNotFound,
                "sdk.media.save.message_not_found",
            )
        })
    }

    pub(crate) fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    pub(crate) async fn find_local_message(&self, message_id: &str) -> Result<Option<IMMessage>> {
        let messages = self.messages.as_ref().ok_or_else(|| {
            crate::error::CoreSdkError::localized(
                crate::error::ErrorCode::OperationNotSupported,
                "sdk.media.save.unavailable",
            )
        })?;
        self.session_guard.run(messages.get_raw(message_id)).await
    }
}
