use flare_im_core_protocol::common::{
    ContentVisibility, MessageRetentionLifecycle, MessageRetentionPolicy, MessageRetentionState,
    MessageType, RetentionMode, RetentionTrigger,
};

use super::IMMessage;
use crate::error::{CoreSdkError, ErrorCode, Result};

pub(crate) const MAX_RETAINED_IMAGE_BYTES: usize = 512 * 1024;
pub(crate) const MAX_RETAINED_TEXT_BYTES: usize = 8192;

pub(crate) fn after_read_policy(kind: MessageType) -> Result<MessageRetentionPolicy> {
    let seconds = match kind {
        MessageType::Text => 10,
        MessageType::Image => 0,
        _ => return Err(invalid_retained_content()),
    };
    Ok(MessageRetentionPolicy {
        mode: RetentionMode::AfterRead.into(),
        trigger: RetentionTrigger::AfterRead.into(),
        expire_after_seconds: Some(seconds),
        visibility_after_expiration: ContentVisibility::Purged.into(),
        ..Default::default()
    })
}

pub(crate) fn invalid_retained_content() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        "sdk.message.retention.invalid_content",
    )
}

pub(crate) fn retained_image_valid(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_RETAINED_IMAGE_BYTES
        && (bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xff, 0xd8, 0xff]))
}

impl IMMessage {
    pub(crate) fn consumption_deadline(&self, recipient: &str) -> Option<i64> {
        let policy = self.retention_policy.as_ref()?;
        let state = self.retention_state.as_ref()?;
        if self.sender_id == recipient
            || policy.mode() != RetentionMode::AfterRead
            || policy.trigger() != RetentionTrigger::AfterRead
            || state.lifecycle() != MessageRetentionLifecycle::Active
            || state.content_visibility() != ContentVisibility::Hidden
            || state.first_triggered_at.is_some()
            || state.expired_at.is_some()
            || state.purged_at.is_some()
        {
            return None;
        }
        state.expire_at.filter(|deadline| *deadline > 0)
    }

    pub(crate) fn after_read(&self) -> bool {
        self.retention_policy
            .as_ref()
            .is_some_and(|policy| policy.mode() == RetentionMode::AfterRead)
    }

    pub(crate) fn content_restricted(&self) -> bool {
        self.after_read()
            || self
                .retention_state
                .as_ref()
                .is_some_and(crate::domain::retention_hides_content)
    }
}

/// The result of the server's atomic consume. The payload never enters a projection or an event.
pub(crate) struct ConsumedMessage {
    pub content: Vec<u8>,
    pub state: MessageRetentionState,
    pub server_time_ms: i64,
}

/// A single presentation, never reloaded from a stored message.
#[derive(Default)]
pub struct OpenedMessage {
    pub text: Option<String>,
    pub image: Option<Vec<u8>>,
    pub first_triggered_at: Option<i64>,
    pub expire_at: Option<i64>,
    pub expired: bool,
    pub remaining_ms: i64,
}

impl OpenedMessage {
    pub(crate) fn expired(state: Option<&MessageRetentionState>) -> Self {
        Self {
            expired: true,
            first_triggered_at: state.and_then(|s| s.first_triggered_at),
            expire_at: state.and_then(|s| s.expire_at),
            ..Default::default()
        }
    }
}

impl ConsumedMessage {
    pub(crate) fn open(self, kind: MessageType, elapsed_ms: u64) -> Result<OpenedMessage> {
        let mut opened = OpenedMessage::expired(Some(&self.state));
        if matches!(
            self.state.lifecycle(),
            MessageRetentionLifecycle::Expired | MessageRetentionLifecycle::Purged
        ) {
            return Ok(opened);
        }
        let invalid = || {
            CoreSdkError::localized(
                ErrorCode::SerializationError,
                "sdk.message.retention.invalid_grant",
            )
        };
        let first = self.state.first_triggered_at.ok_or_else(invalid)?;
        let deadline = self.state.expire_at.ok_or_else(invalid)?;
        if self.state.lifecycle() != MessageRetentionLifecycle::Scheduled
            || self.state.content_visibility() != ContentVisibility::Available
            || first <= 0
            || first > self.server_time_ms
            || deadline <= first
        {
            return Err(invalid());
        }
        let limit = if kind == MessageType::Text {
            10_000
        } else {
            86_400_000
        };
        if deadline.saturating_sub(first) > limit {
            return Err(invalid());
        }
        let elapsed = i64::try_from(elapsed_ms).unwrap_or(i64::MAX);
        let remaining = deadline
            .saturating_sub(self.server_time_ms)
            .saturating_sub(elapsed);
        if remaining <= 0 {
            return Ok(opened);
        }
        match kind {
            MessageType::Text
                if !self.content.is_empty() && self.content.len() <= MAX_RETAINED_TEXT_BYTES =>
            {
                opened.text = Some(String::from_utf8(self.content).map_err(|_| invalid())?);
            }
            MessageType::Image if retained_image_valid(&self.content) => {
                opened.image = Some(self.content)
            }
            _ => return Err(invalid()),
        }
        opened.expired = false;
        opened.remaining_ms = remaining;
        Ok(opened)
    }
}
