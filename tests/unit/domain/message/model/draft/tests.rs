use super::{MessageActor, MessageDraftService};
use crate::domain::IMMessage;
use flare_proto::common::Message;

#[test]
fn draft_service_fills_required_identity_fields() {
    let service = MessageDraftService::default();
    let actor = MessageActor::require("user-1".to_string()).unwrap();
    let mut message = IMMessage::new(Message::default());
    message.conversation_id = "conv-1".to_string();

    let prepared = service.prepare_outbound_message(&actor, &crate::runtime::executor::PlatformClock, <crate::runtime::executor::PlatformClock as crate::domain::message::port::MessageIdentity>::next_client_id, message).unwrap();

    assert_eq!(prepared.sender_id, "user-1");
    assert!(!prepared.client_msg_id.is_empty());
    assert!(prepared.created_at > 0);
    assert_eq!(prepared.client_created_at, prepared.created_at);
}
