use base64::Engine as _;
use flare_im_core_protocol::common::{
    ContentVisibility, MessageRetentionLifecycle, MessageRetentionState,
};
use serde::{Deserialize, Serialize};

use super::{HttpApiResponse, HttpClient, unwrap_api_response};
use crate::domain::message::model::retention::{ConsumedMessage, MAX_RETAINED_IMAGE_BYTES};
use crate::domain::message::port::MessageRetentionPort;
use crate::error::{CoreSdkError, ErrorCode, Result};

#[derive(Serialize)]
struct ConsumeRequest<'a> {
    conversation_id: &'a str,
    message_id: &'a str,
}

#[derive(Deserialize)]
struct ConsumeResponse {
    #[serde(default)]
    content: String,
    state: RetentionState,
    server_time_ms: i64,
}

#[derive(Deserialize)]
struct RetentionState {
    lifecycle: String,
    content_visibility: String,
    first_triggered_at: Option<i64>,
    expire_at: Option<i64>,
    expired_at: Option<i64>,
    purged_at: Option<i64>,
}

impl TryFrom<ConsumeResponse> for ConsumedMessage {
    type Error = CoreSdkError;

    fn try_from(response: ConsumeResponse) -> Result<Self> {
        let invalid = || {
            CoreSdkError::localized(
                ErrorCode::SerializationError,
                "sdk.message.retention.invalid_grant",
            )
        };
        let state = response.state;
        let lifecycle =
            MessageRetentionLifecycle::from_str_name(&state.lifecycle).ok_or_else(invalid)?;
        let visibility =
            ContentVisibility::from_str_name(&state.content_visibility).ok_or_else(invalid)?;
        if response.content.len() > MAX_RETAINED_IMAGE_BYTES.div_ceil(3) * 4
            || response.server_time_ms <= 0
        {
            return Err(invalid());
        }
        Ok(Self {
            content: base64::engine::general_purpose::STANDARD
                .decode(response.content)
                .map_err(|_| invalid())?,
            state: MessageRetentionState {
                lifecycle: lifecycle.into(),
                content_visibility: visibility.into(),
                first_triggered_at: state.first_triggered_at,
                expire_at: state.expire_at,
                expired_at: state.expired_at,
                purged_at: state.purged_at,
                triggered_by_user_id: None,
            },
            server_time_ms: response.server_time_ms,
        })
    }
}

#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl MessageRetentionPort for HttpClient {
    async fn consume(
        &self,
        recipient: &str,
        conversation_id: &str,
        message_id: &str,
    ) -> Result<ConsumedMessage> {
        let changed =
            || CoreSdkError::localized(ErrorCode::PermissionDenied, "sdk.message.session_changed");
        let context = self.request_context().ok_or_else(changed)?;
        let (token, app, epoch) = context
            .bearer_for_user(recipient)
            .await
            .ok_or_else(changed)?;
        let pinned = self.pinned_core_auth(token, recipient, &app).await;
        context.ensure_core_epoch(epoch).await?;
        let request = ConsumeRequest {
            conversation_id,
            message_id,
        };
        // A response lost after consumption cannot safely be replayed, even on bearer renewal.
        let body: HttpApiResponse<ConsumeResponse> = pinned
            .without_retries()
            .post("/api/v1/messages/consume", &request)
            .await?;
        context.ensure_core_epoch(epoch).await?;
        unwrap_api_response(body, "consume message")?.try_into()
    }
}
