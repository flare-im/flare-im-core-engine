//! 送达确认的合并：一小段时间内各会话处理到的最大 seq（与没有 seq 的个人通知的消息 ID）合成一个
//! 批确认发出。
//!
//! 消息常常成串到达，逐条确认就是每条消息多一个上行帧。确认是取最大值语义，所以只留每个会话的最大
//! seq，攒 [`COALESCE_WINDOW`] 发一次；这个窗口远小于服务端等确认的期限（后台 1.5 秒、前台 3 秒）。
//!
//! 这里只管合并与发送。一条消息该不该确认（谁确认谁负责提示）由调用方在消息到达时判定。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::domain::link::model::Delivery;
use crate::domain::session::port::TaskSpawner;
use crate::infrastructure::transport::socket::PacketSender;
use flare_im_transport::platform::async_time::sleep as delay;

/// 攒多久发一次。
pub(crate) const COALESCE_WINDOW: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Pending {
    /// 会话 → 待确认的最大 seq 与消息 ID。
    highest: HashMap<String, Delivery>,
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

    /// 记下一批已处理完的消息。窗口里的第一批负责定时，到点一起发出。
    pub fn confirm(self: &Arc<Self>, delivered: Vec<Delivery>) {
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
    fn note(&self, delivered: Vec<Delivery>) -> bool {
        let mut pending = self.pending();
        for delivery in delivered {
            if delivery.conversation_id.is_empty()
                || (delivery.seq == 0 && delivery.message_ids.is_empty())
            {
                continue;
            }
            match pending.highest.get_mut(&delivery.conversation_id) {
                Some(known) => known.merge(delivery),
                None => {
                    pending
                        .highest
                        .insert(delivery.conversation_id.clone(), delivery);
                }
            }
        }
        if pending.highest.is_empty() || pending.flush_scheduled {
            return false;
        }
        pending.flush_scheduled = true;
        true
    }

    /// 取走待确认集合（按会话排序，输出稳定）。
    fn drain(&self) -> Vec<Delivery> {
        let mut pending = self.pending();
        pending.flush_scheduled = false;
        let mut highest: Vec<Delivery> = pending.highest.drain().map(|(_, v)| v).collect();
        drop(pending);
        highest.sort_by(|a, b| a.conversation_id.cmp(&b.conversation_id));
        highest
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
#[path = "../../../tests/unit/runtime/notification/delivery_acks/tests.rs"]
mod tests;
