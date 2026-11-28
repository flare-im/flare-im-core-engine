//! 送达确认的合并：一小段时间内各会话处理到的最大 seq 合成一个批确认发出。
//!
//! 消息常常成串到达，逐条确认就是每条消息多一个上行帧。确认是取最大值语义，所以只留每个会话的最大
//! seq，攒 [`COALESCE_WINDOW`] 发一次；这个窗口远小于服务端等确认的期限（后台 1.5 秒、前台 3 秒）。
//!
//! 这里只管合并与发送。一条消息该不该确认（谁确认谁负责提示）由调用方在消息到达时判定。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use flare_proto::common::ConversationAck;

use super::PacketSender;
use crate::domain::session::port::TaskSpawner;
use flare_im_transport::platform::async_time::sleep as delay;

/// 攒多久发一次。
pub(crate) const COALESCE_WINDOW: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Pending {
    /// 会话 → 待确认的最大 seq。
    highest: HashMap<String, u64>,
    /// 已经有一次定时发送在路上。
    flush_scheduled: bool,
}

pub(crate) struct DeliveryAcks {
    tasks: &'static dyn TaskSpawner,
    sender: Arc<PacketSender>,
    pending: Mutex<Pending>,
}

impl DeliveryAcks {
    pub fn new(tasks: &'static dyn TaskSpawner, sender: Arc<PacketSender>) -> Self {
        Self {
            tasks,
            sender,
            pending: Mutex::default(),
        }
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 记下一批已处理完的消息（会话、seq）。窗口里的第一批负责定时，到点一起发出。
    pub fn confirm(self: &Arc<Self>, delivered: Vec<(String, u64)>) {
        if !self.note(delivered) {
            return;
        }
        let acks = Arc::downgrade(self);
        self.tasks.detach(Box::pin(async move {
            delay(COALESCE_WINDOW).await;
            if let Some(acks) = acks.upgrade() {
                acks.flush().await;
            }
        }));
    }

    /// 并入待确认集合；返回是否要为它安排一次定时发送。
    fn note(&self, delivered: Vec<(String, u64)>) -> bool {
        let mut pending = self.pending();
        for (conversation_id, seq) in delivered {
            if conversation_id.is_empty() || seq == 0 {
                continue;
            }
            let highest = pending.highest.entry(conversation_id).or_default();
            *highest = (*highest).max(seq);
        }
        if pending.highest.is_empty() || pending.flush_scheduled {
            return false;
        }
        pending.flush_scheduled = true;
        true
    }

    /// 取走待确认集合（按会话排序，输出稳定）。
    fn drain(&self) -> Vec<ConversationAck> {
        let mut pending = self.pending();
        pending.flush_scheduled = false;
        let mut highest: Vec<(String, u64)> = pending.highest.drain().collect();
        drop(pending);
        highest.sort();
        highest
            .into_iter()
            .map(|(conversation_id, last_delivered_seq)| ConversationAck {
                conversation_id,
                last_delivered_seq,
                ..Default::default()
            })
            .collect()
    }

    /// 立即把攒着的确认发出去（定时到点，或托管前冲刷）。发不出去就丢：确认只对写出它们的那条
    /// 连接有意义，服务端等不到会把消息转给推送，提示不会漏。
    pub async fn flush(&self) {
        let acks = self.drain();
        if acks.is_empty() {
            return;
        }
        let count = acks.len();
        if let Err(error) = self.sender.send_delivery_acks(acks).await {
            tracing::debug!(%error, count, "delivery confirmations were not sent");
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/infrastructure/protocol/delivery_acks/tests.rs"]
mod tests;
