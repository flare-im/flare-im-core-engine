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
mod posted_card_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn posted_card_needs_a_conversation_and_a_message() {
        let full =
            json!({"posted": {"conversationId": "g", "serverMsgId": "s", "clientMsgId": "c"}});
        assert_eq!(
            PostedCard::from_result(&full).map(|card| card.client_msg_id),
            Some(Some("c".to_owned()))
        );
        assert!(PostedCard::from_result(&json!({"posted": {"conversationId": "g"}})).is_none());
        assert!(PostedCard::from_result(&json!({})).is_none());
    }
}
