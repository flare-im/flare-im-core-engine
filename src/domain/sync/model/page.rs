//! 同步页的领域形状：同步协议层把服务端回包换成这些类型，落库与收敛用例只认它们。
//! 消息与事件本身是 Core 共享内核记录（coding §1.1 M2 例外），原样带着。

use flare_proto::common::{Event, Message};

use crate::domain::Conversation;

/// 同步页里一个 seq 位置上的内容。
#[derive(Clone, Debug, PartialEq)]
pub enum SyncPageItem {
    Message(Message),
    Event(Event),
    /// skip / tombstone：服务端证明这个 seq 上没有消息行。
    Absent,
    /// 缺 payload：不猜它是什么。
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SyncPageEntry {
    /// item 自带的会话 seq（0 表示没带，按 payload 里的 seq 算）。
    pub conversation_seq: u64,
    pub item: SyncPageItem,
}

impl SyncPageEntry {
    /// 这个位置的 seq：item 自带的优先，否则取消息或事件上的 seq。
    pub fn seq(&self) -> u64 {
        if self.conversation_seq > 0 {
            return self.conversation_seq;
        }
        match &self.item {
            SyncPageItem::Message(message) => message.conversation_seq,
            SyncPageItem::Event(event) => event.conversation_seq,
            SyncPageItem::Absent | SyncPageItem::Missing => 0,
        }
    }
}

/// 单会话的一页同步结果。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncPage {
    pub conversation_id: String,
    pub entries: Vec<SyncPageEntry>,
    pub max_conversation_seq: u64,
    pub next_cursor: String,
    pub has_more: bool,
}

/// 会话列表的一页同步结果。
#[derive(Clone, Debug, Default)]
pub struct ConversationsPage {
    pub conversations: Vec<Conversation>,
    pub next_cursor: String,
    pub has_more: bool,
}

/// 快照切换时一个会话的快照行：最新若干条消息与服务端权威的已读、未读。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapshotRow {
    pub conversation_id: String,
    pub messages: Vec<Message>,
    pub last_conversation_seq: u64,
    pub last_read_seq: u64,
    pub unread_count: u32,
}
