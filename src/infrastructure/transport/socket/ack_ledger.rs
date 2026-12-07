//! 最近发出的已读 / 送达回执：换了新连接后补发一次。
//!
//! 回执写进一条正在死去的连接时，本端以为发出去了、服务端其实没收到：他端未读数会停在旧值，
//! 直到用户下一次阅读才自愈。回执是取最大值语义、可重复发送的，所以新连接就绪后把断链前一段时间里
//! 发过的回执（每个会话只留最大值）再发一次即可，不必知道哪些真的丢了。
//!
//! 有界：最多记 [`MAX_ENTRIES`] 个会话的最新回执，超出时淘汰最久没发过的。

use std::collections::HashMap;

use flare_im_core_protocol_grpc_types::common::Ack;
use flare_im_core_protocol_grpc_types::common::ack::Payload as AckPayload;

/// 记录上限（会话数 × 回执种类）。
pub const MAX_ENTRIES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AckKind {
    Read,
    Delivered,
}

#[derive(Debug, Clone)]
struct Entry {
    ack: Ack,
    seq: u64,
    sent_at_ms: u64,
}

#[derive(Debug, Default)]
pub struct AckLedger {
    entries: HashMap<(AckKind, String), Entry>,
}

impl AckLedger {
    /// 记下一个已发出的回执；同一会话只保留序号最大的那个。批确认里的已读与送达回执逐条记。
    /// 其它种类的回执不记（不是取最大值语义）。
    pub fn record(&mut self, ack: &Ack, sent_at_ms: u64) {
        let Some(AckPayload::Batch(batch)) = ack.payload.as_ref() else {
            self.keep(ack, sent_at_ms);
            return;
        };
        // 批确认拆开按会话记：补发时各会话仍各取最大值，账本里也不必留整批。
        let single = |payload: AckPayload| Ack {
            ack_id: None,
            ack_at: ack.ack_at,
            payload: Some(payload),
        };
        for delivered in &batch.conversation_acks {
            self.keep(
                &single(AckPayload::Conversation(delivered.clone())),
                sent_at_ms,
            );
        }
        for read in &batch.read_acks {
            self.keep(&single(AckPayload::Read(read.clone())), sent_at_ms);
        }
    }

    fn keep(&mut self, ack: &Ack, sent_at_ms: u64) {
        let (kind, conversation_id, seq) = match ack.payload.as_ref() {
            Some(AckPayload::Read(read)) => (AckKind::Read, &read.conversation_id, read.read_seq),
            Some(AckPayload::Conversation(delivered)) => (
                AckKind::Delivered,
                &delivered.conversation_id,
                delivered.last_delivered_seq,
            ),
            _ => return,
        };
        if conversation_id.is_empty() {
            return;
        }
        let key = (kind, conversation_id.clone());
        match self.entries.get_mut(&key) {
            Some(entry) if entry.seq > seq => {}
            Some(entry) => {
                entry.ack = ack.clone();
                entry.seq = seq;
                entry.sent_at_ms = sent_at_ms;
            }
            None => {
                if self.entries.len() >= MAX_ENTRIES
                    && let Some(oldest) = self
                        .entries
                        .iter()
                        .min_by_key(|(_, entry)| entry.sent_at_ms)
                        .map(|(key, _)| key.clone())
                {
                    self.entries.remove(&oldest);
                }
                self.entries.insert(
                    key,
                    Entry {
                        ack: ack.clone(),
                        seq,
                        sent_at_ms,
                    },
                );
            }
        }
    }

    /// `since_ms` 之后发过的回执（每个会话的最大值），按发出先后排序。
    pub fn since(&self, since_ms: u64) -> Vec<Ack> {
        let mut due: Vec<&Entry> = self
            .entries
            .values()
            .filter(|entry| entry.sent_at_ms >= since_ms)
            .collect();
        due.sort_by_key(|entry| entry.sent_at_ms);
        due.into_iter().map(|entry| entry.ack.clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/socket/ack_ledger/tests.rs"]
mod tests;
