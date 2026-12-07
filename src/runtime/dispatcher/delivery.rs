//! 送达确认：从链路实时到达的消息处理完之后，告诉服务端「这些由我提示」。
//!
//! 服务端对每条需要提示的下行帧都等一个确认，等不到就转给推送通道。确认按会话回，值是该会话处理到
//! 的最大 seq。只有实时到达的消息在这里确认：同步拉回来的不是服务端在等的那些帧。
//!
//! 该不该确认在帧到达、开始处理的那一刻判定（谁确认谁负责提示，见 [`DeviceReach`]）；确认本身等到
//! 消息已交给持久化、提示决策已做出之后才发。

use std::collections::HashMap;
use std::sync::Arc;

use flare_im_core_protocol_grpc_types::common::Event;
use flare_im_core_protocol_grpc_types::common::event::Payload as EventPayload;

use super::Dispatcher;
use crate::runtime::link::DeviceReach;
use crate::runtime::notification::delivery_acks::DeliveryAcks;

/// 分发器的送达确认出口。
pub(super) struct DeliveryConfirmation {
    reach: Arc<DeviceReach>,
    acks: Arc<DeliveryAcks>,
}

impl DeliveryConfirmation {
    pub fn new(reach: Arc<DeviceReach>, acks: Arc<DeliveryAcks>) -> Self {
        Self { reach, acks }
    }
}

/// 各会话的最大 seq。没有会话或没有 seq 的条目确认不了，略过。
pub(super) fn highest_seqs<'a>(
    arrived: impl IntoIterator<Item = (&'a str, u64)>,
) -> Vec<(String, u64)> {
    let mut highest: HashMap<&str, u64> = HashMap::new();
    for (conversation_id, seq) in arrived {
        if conversation_id.is_empty() || seq == 0 {
            continue;
        }
        let known = highest.entry(conversation_id).or_default();
        *known = (*known).max(seq);
    }
    let mut delivered: Vec<(String, u64)> = highest
        .into_iter()
        .map(|(conversation_id, seq)| (conversation_id.to_owned(), seq))
        .collect();
    delivered.sort();
    delivered
}

/// 消息事件里那条消息的会话与 seq。别的事件（已读、撤回、编辑）服务端不等确认。
pub(super) fn arrived_message(event: &Event) -> Option<(&str, u64)> {
    match &event.payload {
        Some(EventPayload::Message(message)) => {
            Some((message.conversation_id.as_str(), message.conversation_seq))
        }
        _ => None,
    }
}

impl Dispatcher {
    /// 一帧到达时定下它的送达确认：该由本进程确认时是帧里各会话的最大 seq，否则为空。
    ///
    /// 必须在处理这一帧的任何等待之前调用。判定属于到达那一刻：托管应答之前到的帧，落库晚于应答
    /// 也仍然确认；应答之后才到的不确认，由推送提示。
    pub(super) fn delivery_due<'a>(
        &self,
        arrived: impl IntoIterator<Item = (&'a str, u64)>,
    ) -> Vec<(String, u64)> {
        match &self.delivery {
            Some(delivery) if delivery.reach.confirms_deliveries() => highest_seqs(arrived),
            _ => Vec::new(),
        }
    }

    /// 这一帧的消息已交给持久化、提示决策已做出（或它们是早已处理过的重复帧）：把到达时定下的确认
    /// 交出去。处理失败的帧不走到这里，服务端等不到确认会转给推送。
    pub(super) fn confirm_delivered(&self, due: Vec<(String, u64)>) {
        if let Some(delivery) = &self.delivery
            && !due.is_empty()
        {
            // 确认了就由本进程提示：记进提示台账，确认在路上丢了、推送照样到达时不再响第二次。
            if let Some(alerts) = &self.alerts {
                alerts.note_confirmed(&due);
            }
            delivery.acks.confirm(due);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/dispatcher/delivery/tests.rs"]
mod tests;
