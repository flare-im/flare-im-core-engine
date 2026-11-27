//! Wire → 领域：同步回包（单会话页、会话列表页、快照行）。

use flare_proto::common::{
    ConversationsSyncRes, SingleConversationSyncRes, SnapshotConversationRow, SyncSliceItem,
    sync_slice_item::Payload,
};

use crate::domain::Conversation;
use crate::domain::sync::{ConversationsPage, SnapshotRow, SyncPage, SyncPageEntry, SyncPageItem};

fn entry(item: &SyncSliceItem) -> SyncPageEntry {
    SyncPageEntry {
        conversation_seq: item.conversation_seq,
        item: match &item.payload {
            Some(Payload::Message(message)) => SyncPageItem::Message(message.clone()),
            Some(Payload::Event(event)) => SyncPageItem::Event(event.clone()),
            Some(Payload::Skip(_)) | Some(Payload::Tombstone(_)) => SyncPageItem::Absent,
            None => SyncPageItem::Missing,
        },
    }
}

impl From<&SingleConversationSyncRes> for SyncPage {
    fn from(response: &SingleConversationSyncRes) -> Self {
        Self {
            conversation_id: response.conversation_id.clone(),
            entries: response.items.iter().map(entry).collect(),
            max_conversation_seq: response.max_conversation_seq,
            next_cursor: response.next_cursor.clone(),
            has_more: response.has_more,
        }
    }
}

impl From<&ConversationsSyncRes> for ConversationsPage {
    fn from(response: &ConversationsSyncRes) -> Self {
        Self {
            conversations: response
                .conversations
                .iter()
                .cloned()
                .map(Conversation::from)
                .collect(),
            next_cursor: response.next_cursor.clone(),
            has_more: response.has_more,
        }
    }
}

impl From<SnapshotConversationRow> for SnapshotRow {
    fn from(row: SnapshotConversationRow) -> Self {
        Self {
            conversation_id: row.conversation_id,
            messages: row.messages,
            last_conversation_seq: row.last_conversation_seq,
            last_read_seq: row.last_read_seq,
            unread_count: row.unread_count.max(0) as u32,
        }
    }
}
