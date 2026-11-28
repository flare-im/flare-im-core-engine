use flare_proto::common::event::Payload as DomainEventPayload;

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

    for item in &response.entries {
        match &item.item {
            SyncPageItem::Absent => {
                if item.conversation_seq > known_seq {
                    covered_item_seqs.push(item.conversation_seq);
                    // 服务端已证明这个 seq 上没有消息行，本地永远不会有对应记录。
                    absent_item_seqs.push(item.conversation_seq);
                    has_decoded_items = true;
                }
            }
            SyncPageItem::Event(event) => {
                if !is_valid_sync_event(event) {
                    continue;
                }
                has_decoded_items = true;
                let item_seq = sync_item_seq(item.conversation_seq, event.conversation_seq);
                if let Some(DomainEventPayload::Message(message)) = &event.payload {
                    if item_seq > known_seq {
                        covered_item_seqs.push(item_seq);
                        messages.push(crate::domain::IMMessage::new(message.clone()));
                    }
                } else {
                    events.push(event.clone());
                    event_item_seqs.push(if item_seq > known_seq { item_seq } else { 0 });
                }
            }
            SyncPageItem::Message(message) => {
                if !is_valid_sync_message(message) {
                    continue;
                }
                has_decoded_items = true;
                let item_seq = sync_item_seq(item.conversation_seq, message.conversation_seq);
                if item_seq > known_seq {
                    covered_item_seqs.push(item_seq);
                    messages.push(crate::domain::IMMessage::new(message.clone()));
                }
            }
            SyncPageItem::Missing => {
                tracing::warn!(
                    seq = item.conversation_seq,
                    "同步切片 item 缺少 payload，已拒绝猜测式解码"
                );
            }
        }
    }

    DecodedSingleConversationItems {
        messages,
        events,
        event_item_seqs,
        covered_item_seqs,
        absent_item_seqs,
        has_decoded_items,
    }
}

fn sync_item_seq(item_seq: u64, payload_seq: u64) -> u64 {
    if item_seq > 0 { item_seq } else { payload_seq }
}

fn is_valid_sync_event(event: &flare_proto::common::Event) -> bool {
    event.payload.is_some() && event.r#type != 0
}

fn is_valid_sync_message(message: &flare_proto::common::Message) -> bool {
    message.conversation_seq > 0
        || !message.server_id.trim().is_empty()
        || !message.client_msg_id.trim().is_empty()
        || !message.conversation_id.trim().is_empty()
}
#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/sync/apply/decoding/tests.rs"]
mod tests;
