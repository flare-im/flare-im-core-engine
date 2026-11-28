use super::*;
use serde_json::json;

#[test]
fn posted_card_needs_a_conversation_and_a_message() {
    let full = json!({"posted": {"conversationId": "g", "serverMsgId": "s", "clientMsgId": "c"}});
    assert_eq!(
        PostedCard::from_result(&full).map(|card| card.client_msg_id),
        Some(Some("c".to_owned()))
    );
    assert!(PostedCard::from_result(&json!({"posted": {"conversationId": "g"}})).is_none());
    assert!(PostedCard::from_result(&json!({})).is_none());
}
