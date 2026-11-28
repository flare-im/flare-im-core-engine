//! Typed view of the card Core posted for a plugin create.

use serde_json::Value;

/// The card Core posted for a successful create (`data.posted`), typed so hosts
/// do not read the plugin result: `{conversationId, serverMsgId, clientMsgId?}`.
/// The card itself reaches the timeline with the conversation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostedCard {
    pub conversation_id: String,
    pub server_msg_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_msg_id: Option<String>,
}

impl PostedCard {
    /// `None` when the result posted nothing or names no conversation and message.
    pub fn from_result(data: &Value) -> Option<Self> {
        let posted = data.get("posted")?;
        let text = |key: &str| {
            posted
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        Some(Self {
            conversation_id: text("conversationId")?,
            server_msg_id: text("serverMsgId")?,
            client_msg_id: text("clientMsgId"),
        })
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/extension/capability/posted/posted_card_tests.rs"]
mod posted_card_tests;
