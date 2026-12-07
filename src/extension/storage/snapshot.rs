use crate::domain::{IMMessage, PendingSendVo};
use crate::{CoreSdkError, ErrorCode, Result};
use flare_im_core_protocol_grpc_types::common::{MessageRetentionPolicy, MessageRetentionState};
use prost::Message;
use serde::{Deserialize, Serialize};

/// Storage snapshots retain fields intentionally omitted from the app-facing message JSON.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMessage {
    #[serde(flatten)]
    message: IMMessage,
    #[serde(default)]
    encoded_content: Vec<u8>,
    #[serde(default)]
    retention_policy: Option<Vec<u8>>,
    #[serde(default)]
    retention_state: Option<Vec<u8>>,
}

impl From<IMMessage> for StoredMessage {
    fn from(mut message: IMMessage) -> Self {
        Self {
            encoded_content: std::mem::take(&mut message.encoded_content),
            retention_policy: message
                .retention_policy
                .take()
                .map(|policy| policy.encode_to_vec()),
            retention_state: message
                .retention_state
                .take()
                .map(|state| state.encode_to_vec()),
            message,
        }
    }
}

impl TryFrom<StoredMessage> for IMMessage {
    type Error = CoreSdkError;
    fn try_from(stored: StoredMessage) -> Result<Self> {
        let mut message = stored.message;
        message.encoded_content = stored.encoded_content;
        message.retention_policy = stored
            .retention_policy
            .map(|bytes| MessageRetentionPolicy::decode(bytes.as_slice()))
            .transpose()
            .map_err(|error| {
                CoreSdkError::localized(ErrorCode::DatabaseError, error.to_string())
            })?;
        message.retention_state = stored
            .retention_state
            .map(|bytes| MessageRetentionState::decode(bytes.as_slice()))
            .transpose()
            .map_err(|error| {
                CoreSdkError::localized(ErrorCode::DatabaseError, error.to_string())
            })?;
        message.materialize_encoded_content_from_elem();
        message.restore_app_card_projection()?;
        Ok(message)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StoredPendingSend {
    client_msg_id: String,
    conversation_id: String,
    message: StoredMessage,
    enqueued_at_ms: u64,
}

impl From<PendingSendVo> for StoredPendingSend {
    fn from(entry: PendingSendVo) -> Self {
        Self {
            client_msg_id: entry.client_msg_id,
            conversation_id: entry.conversation_id,
            message: entry.message.into(),
            enqueued_at_ms: entry.enqueued_at_ms,
        }
    }
}

impl TryFrom<StoredPendingSend> for PendingSendVo {
    type Error = CoreSdkError;
    fn try_from(entry: StoredPendingSend) -> Result<Self> {
        Ok(Self {
            client_msg_id: entry.client_msg_id,
            conversation_id: entry.conversation_id,
            message: entry.message.try_into()?,
            enqueued_at_ms: entry.enqueued_at_ms,
        })
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/extension/storage/snapshot/tests.rs"]
mod tests;
