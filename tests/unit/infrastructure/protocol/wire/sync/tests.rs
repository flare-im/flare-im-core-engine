use super::SyncPage;
use flare_im_core_protocol_grpc_types::common::{
    Event, Message, SingleConversationSyncRes, SyncSkipItem, SyncSliceItem,
    event::Payload as EventPayload, sync_slice_item::Payload as SyncSliceItemPayload,
};

fn message_at_seq(items: Vec<SyncSliceItem>, seq: u64) -> Option<Message> {
    SyncPage::from(SingleConversationSyncRes {
        items,
        ..Default::default()
    })
    .into_message_at_seq(seq)
}

fn message(server_id: &str, seq: u64) -> Message {
    Message {
        server_id: server_id.into(),
        conversation_seq: seq,
        ..Default::default()
    }
}

#[test]
fn the_message_at_the_seq_is_picked_from_message_or_event_items() {
    let page = vec![
        SyncSliceItem {
            conversation_seq: 6,
            payload: Some(SyncSliceItemPayload::Skip(SyncSkipItem::default())),
            ..Default::default()
        },
        SyncSliceItem {
            conversation_seq: 7,
            payload: Some(SyncSliceItemPayload::Message(message("m7", 7))),
            ..Default::default()
        },
    ];
    assert_eq!(message_at_seq(page.clone(), 7).unwrap().server_id, "m7");
    assert!(
        message_at_seq(page, 6).is_none(),
        "a skipped seq has no message"
    );
    let event = vec![SyncSliceItem {
        conversation_seq: 9,
        payload: Some(SyncSliceItemPayload::Event(Event {
            payload: Some(EventPayload::Message(message("m9", 0))),
            ..Default::default()
        })),
        ..Default::default()
    }];
    assert_eq!(message_at_seq(event.clone(), 9).unwrap().server_id, "m9");
    assert!(message_at_seq(event, 8).is_none());
}
