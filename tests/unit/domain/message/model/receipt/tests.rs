use super::*;
use crate::domain::message::model::MessageLocalState;

fn message(conversation_type: ConversationType, status: MessageStatus, seq: u64) -> IMMessage {
    let mut message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
        server_id: if seq > 0 {
            format!("s{seq}")
        } else {
            String::new()
        },
        client_msg_id: "c1".into(),
        conversation_id: "conv-1".into(),
        conversation_type: conversation_type as i32,
        sender_id: "me".into(),
        conversation_seq: seq,
        status: status as i32,
        ..Default::default()
    })
    .unwrap();
    message.conversation_seq = seq;
    message.status = status;
    message
}

fn summary(read: u32, unread: u32) -> MessageReadSummary {
    MessageReadSummary {
        read_count: read,
        unread_count: unread,
        total: read + unread,
    }
}

#[test]
fn local_states_project_to_pending_sending_and_failed() {
    let built = message(ConversationType::Single, MessageStatus::Unspecified, 0);
    assert_eq!(built.receipt_view().status, MessageReceiptStatus::Pending);
    let created = message(ConversationType::Single, MessageStatus::Created, 0);
    assert_eq!(created.receipt_view().status, MessageReceiptStatus::Sending);
    let mut uploading = message(ConversationType::Group, MessageStatus::Unspecified, 0);
    uploading.local_state = MessageLocalState {
        uploading: true,
        ..Default::default()
    };
    assert_eq!(
        uploading.receipt_view().status,
        MessageReceiptStatus::Sending
    );
    let mut failed = message(ConversationType::Single, MessageStatus::Created, 0);
    failed.local_state.failed = true;
    assert_eq!(failed.receipt_view().status, MessageReceiptStatus::Failed);
    let wire_failed = message(ConversationType::Single, MessageStatus::Failed, 0);
    assert_eq!(
        wire_failed.receipt_view().status,
        MessageReceiptStatus::Failed
    );
    // A server sequence means the server has it, whatever the stale wire status says.
    let acknowledged = message(ConversationType::Single, MessageStatus::Created, 9);
    assert_eq!(
        acknowledged.receipt_view().status,
        MessageReceiptStatus::Sent
    );
}

#[test]
fn single_chats_read_from_the_peer_read_mark_and_ignore_summaries() {
    let mut sent = message(ConversationType::Single, MessageStatus::Persisted, 3);
    assert_eq!(sent.receipt_view().status, MessageReceiptStatus::Sent);
    sent.is_read = true;
    sent.set_read_summary(Some(summary(0, 1)));
    let view = sent.receipt_view();
    assert_eq!(view.status, MessageReceiptStatus::Read);
    assert_eq!(view.read_summary, None, "single chats have no summary");
}

#[test]
fn group_messages_are_read_only_when_the_summary_says_all_read() {
    let mut message = message(ConversationType::Group, MessageStatus::Sent, 5);
    // Someone read it, but without a summary a group message stays sent.
    message.is_read = true;
    assert_eq!(
        message.receipt_view(),
        MessageReceiptView {
            status: MessageReceiptStatus::Sent,
            read_summary: None
        }
    );
    message.set_read_summary(Some(summary(2, 3)));
    assert_eq!(
        message.receipt_view(),
        MessageReceiptView {
            status: MessageReceiptStatus::Sent,
            read_summary: Some(summary(2, 3))
        }
    );
    message.set_read_summary(Some(summary(5, 0)));
    assert_eq!(message.receipt_view().status, MessageReceiptStatus::Read);
    // An empty or inconsistent summary is not shown.
    message.set_read_summary(Some(summary(0, 0)));
    assert_eq!(message.read_summary(), None);
    message.attributes.insert(
        READ_SUMMARY_JSON_KEY.into(),
        r#"{"readCount":1,"unreadCount":1,"total":5}"#.into(),
    );
    assert_eq!(message.read_summary(), None);
    message.set_read_summary(None);
    assert!(!message.attributes.contains_key(READ_SUMMARY_JSON_KEY));
}

#[test]
fn the_summary_rides_as_receipt_never_as_an_attribute_or_on_the_wire() {
    let mut message = message(ConversationType::Group, MessageStatus::Sent, 5);
    message.set_read_summary(Some(summary(1, 2)));
    let json = serde_json::to_value(&message).unwrap();
    assert_eq!(
        json["receipt"],
        serde_json::json!({"status": "sent", "readSummary": {"readCount": 1, "unreadCount": 2, "total": 3}})
    );
    assert!(json["attributes"].get(READ_SUMMARY_JSON_KEY).is_none());
    let wire = message.to_proto();
    assert!(!wire.attributes.contains_key(READ_SUMMARY_JSON_KEY));
    // A summary planted in an incoming message's attributes is dropped.
    let mut incoming = wire.clone();
    incoming.attributes.insert(
        READ_SUMMARY_JSON_KEY.into(),
        r#"{"readCount":9,"unreadCount":0,"total":9}"#.into(),
    );
    assert!(
        !IMMessage::try_from(incoming)
            .unwrap()
            .attributes
            .contains_key(READ_SUMMARY_JSON_KEY)
    );
}
