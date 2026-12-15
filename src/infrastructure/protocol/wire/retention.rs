use base64::Engine as _;
use flare_im_core_protocol::common::{
    ContentVisibility, MessageRetentionLifecycle, MessageRetentionPolicy, MessageRetentionState,
    RetentionMode,
};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::message::model::OpenedMessage;

#[derive(Serialize, Deserialize)]
#[serde(remote = "MessageRetentionLifecycle", rename_all = "camelCase")]
enum Lifecycle {
    Unspecified,
    None,
    Active,
    Scheduled,
    Expired,
    Purged,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "ContentVisibility", rename_all = "camelCase")]
enum Visibility {
    Unspecified,
    Available,
    Hidden,
    Redacted,
    Purged,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MessageRetentionState")]
pub(super) struct RetentionView {
    #[serde(with = "Lifecycle")]
    #[schemars(with = "String")]
    lifecycle: MessageRetentionLifecycle,
    #[serde(with = "Visibility")]
    #[schemars(with = "String")]
    content_visibility: ContentVisibility,
    first_triggered_at: Option<i64>,
    expire_at: Option<i64>,
    expired_at: Option<i64>,
    purged_at: Option<i64>,
}

impl From<&MessageRetentionState> for RetentionView {
    fn from(state: &MessageRetentionState) -> Self {
        Self {
            lifecycle: state.lifecycle(),
            content_visibility: state.content_visibility(),
            first_triggered_at: state.first_triggered_at,
            expire_at: state.expire_at,
            expired_at: state.expired_at,
            purged_at: state.purged_at,
        }
    }
}

pub(super) fn deserialize_state<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<MessageRetentionState>, D::Error> {
    Ok(
        Option::<RetentionView>::deserialize(deserializer)?.map(|state| MessageRetentionState {
            lifecycle: state.lifecycle.into(),
            content_visibility: state.content_visibility.into(),
            first_triggered_at: state.first_triggered_at,
            expire_at: state.expire_at,
            expired_at: state.expired_at,
            purged_at: state.purged_at,
            triggered_by_user_id: None,
        }),
    )
}

pub(super) fn deserialize_policy<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<MessageRetentionPolicy>, D::Error> {
    match Option::<String>::deserialize(deserializer)?.as_deref() {
        None => Ok(None),
        Some("afterRead") => Ok(Some(MessageRetentionPolicy {
            mode: RetentionMode::AfterRead.into(),
            ..Default::default()
        })),
        Some(_) => Err(serde::de::Error::custom("unknown retentionPolicy")),
    }
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "OpenedMessage")]
struct OpenedMessageWire<'a> {
    text: Option<&'a str>,
    image_base64: Option<String>,
    first_triggered_at: Option<i64>,
    expire_at: Option<i64>,
    expired: bool,
    remaining_ms: i64,
}

impl Serialize for OpenedMessage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        OpenedMessageWire {
            text: self.text.as_deref(),
            image_base64: self
                .image
                .as_ref()
                .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
            first_triggered_at: self.first_triggered_at,
            expire_at: self.expire_at,
            expired: self.expired,
            remaining_ms: self.remaining_ms,
        }
        .serialize(serializer)
    }
}
