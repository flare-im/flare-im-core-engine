use flare_im_core_protocol_grpc_types::common::event::Payload as DomainEventPayload;

use crate::domain::sync::{SyncPage, SyncPageItem};

use crate::application::commands::sync::apply::models::DecodedSingleConversationItems;

pub(crate) fn decode_single_conversation_items(
    response: &SyncPage,
    known_seq: u64,
) -> DecodedSingleConversationItems {
    let mut events = Vec::new();
    let mut event_item_seqs = Vec::new();
    let mut messages = Vec::new();
    let mut covered_item_seqs = Vec::new();
    let mut absent_item_seqs = Vec::new();
    let mut has_decoded_items = false;
    let mut has_invalid_entries = false;

    for item in &response.entries {
        let (item_seq, message) = match &item.item {
            SyncPageItem::Absent => {
                if item.conversation_seq > known_seq {
                    covered_item_seqs.push(item.conversation_seq);
                    // 服务端已证明这个 seq 上没有消息行，本地永远不会有对应记录。
                    absent_item_seqs.push(item.conversation_seq);
                    has_decoded_items = true;
                }
                continue;
            }
            SyncPageItem::Event(event) => {
                if !is_valid_sync_event(event) {
                    has_invalid_entries = true;
                    continue;
                }
                let item_seq = sync_item_seq(item.conversation_seq, event.conversation_seq);
                if let Some(DomainEventPayload::Message(message)) = &event.payload {
                    (item_seq, message)
                } else {
                    has_decoded_items = true;
                    events.push(event.clone());
                    event_item_seqs.push(if item_seq > known_seq { item_seq } else { 0 });
                    continue;
                }
            }
            SyncPageItem::Message(message) => {
                if !is_valid_sync_message(message) {
                    has_invalid_entries = true;
                    continue;
                }
                (
                    sync_item_seq(item.conversation_seq, message.conversation_seq),
                    message,
                )
            }
            SyncPageItem::Missing => {
                has_invalid_entries = true;
                tracing::warn!(
                    seq = item.conversation_seq,
                    "同步切片 item 缺少 payload，已拒绝猜测式解码"
                );
                continue;
            }
        };
        if item_seq > known_seq {
            match crate::domain::IMMessage::try_from(message.clone()) {
                Ok(message) => {
                    covered_item_seqs.push(item_seq);
                    messages.push(message);
                }
                Err(error) => {
                    has_invalid_entries = true;
                    tracing::warn!(seq = item_seq, %error, "invalid message in sync page");
                    continue;
                }
            }
        }
        has_decoded_items = true;
    }

    DecodedSingleConversationItems {
        messages,
        events,
        event_item_seqs,
        covered_item_seqs,
        absent_item_seqs,
        has_decoded_items,
        has_invalid_entries,
    }
}

fn sync_item_seq(item_seq: u64, payload_seq: u64) -> u64 {
    if item_seq > 0 { item_seq } else { payload_seq }
}

fn is_valid_sync_event(event: &flare_im_core_protocol_grpc_types::common::Event) -> bool {
    event.payload.is_some() && event.r#type != 0
}

fn is_valid_sync_message(message: &flare_im_core_protocol_grpc_types::common::Message) -> bool {
    message.conversation_seq > 0
        || !message.server_id.trim().is_empty()
        || !message.client_msg_id.trim().is_empty()
        || !message.conversation_id.trim().is_empty()
}
#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/sync/apply/decoding/tests.rs"]
mod tests;
