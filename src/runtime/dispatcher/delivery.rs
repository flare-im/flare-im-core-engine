//! 送达确认：从链路实时到达的消息处理完之后，告诉服务端「这些由我提示」。
//!
//! 服务端对每条需要提示的下行帧都等一个确认，等不到就转给推送通道。确认按会话回，值是该会话处理到
//! 的最大 seq；没有 seq 的个人通知按服务端消息 ID 逐条点到。只有实时到达的消息在这里确认：同步拉
//! 回来的不是服务端在等的那些帧。
//!
//! 确认即负责（谁确认谁负责提示，见 [`DeviceReach`]）：帧到达时先判一次，消息交给持久化、提示决策
//! 做出之后、真正确认之前再判一次。两次都归本进程提示才确认。

use std::collections::HashMap;
use std::sync::Arc;

use flare_im_core_protocol::common::Event;
use flare_im_core_protocol::common::event::Payload as EventPayload;

use super::Dispatcher;
use crate::domain::link::model::Delivery;
use crate::runtime::link::DeviceReach;
use crate::runtime::notification::delivery_acks::DeliveryAcks;
use crate::runtime::notification::{AlertReach, AlertSurface};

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

/// 按会话合成确认（会话、seq、服务端消息 ID）：带 seq 的取最大 seq，没有 seq 的记消息 ID。没有会话、
/// 或既没有 seq 也没有消息 ID 的条目确认不了，略过。
pub(super) fn deliveries<'a>(
    arrived: impl IntoIterator<Item = (&'a str, u64, &'a str)>,
) -> Vec<Delivery> {
    let mut by_conversation: HashMap<&str, Delivery> = HashMap::new();
    for (conversation_id, seq, message_id) in arrived {
        if conversation_id.is_empty() || (seq == 0 && message_id.is_empty()) {
            continue;
        }
        by_conversation
            .entry(conversation_id)
            .or_insert_with(|| Delivery {
                conversation_id: conversation_id.to_owned(),
                ..Delivery::default()
            })
            .merge(Delivery {
                conversation_id: String::new(),
                seq,
                message_ids: if seq == 0 {
                    vec![message_id.to_owned()]
                } else {
                    Vec::new()
                },
            });
    }
    let mut delivered: Vec<Delivery> = by_conversation.into_values().collect();
    delivered.sort_by(|a, b| a.conversation_id.cmp(&b.conversation_id));
    delivered
}

/// 消息事件里那条消息的会话、seq 与服务端消息 ID。别的事件（已读、撤回、编辑）服务端不等确认。
pub(super) fn arrived_message(event: &Event) -> Option<(&str, u64, &str)> {
    match &event.payload {
        Some(EventPayload::Message(message)) => Some((
            message.conversation_id.as_str(),
            message.conversation_seq,
            message.server_id.as_str(),
        )),
        _ => None,
    }
}

impl Dispatcher {
    /// 一帧到达时定下它的送达确认：该由本进程确认时是帧里各会话的确认，否则为空。
    ///
    /// 必须在处理这一帧的任何等待之前调用：托管应答之后才到的帧不确认，由推送提示。处理完确认之前
    /// 还要再判一次（[`Self::confirm_delivered`]）。
    pub(super) fn delivery_due<'a>(
        &self,
        arrived: impl IntoIterator<Item = (&'a str, u64, &'a str)>,
    ) -> Vec<Delivery> {
        match &self.delivery {
            Some(delivery) if delivery.reach.confirms_deliveries() => deliveries(arrived),
            _ => Vec::new(),
        }
    }

    /// 这一帧的消息已交给持久化、提示决策已做出（或它们是早已处理过的重复帧）：此刻仍归本进程提示，
    /// 才把到达时定下的确认交出去。处理期间切到后台而没有展示方、或托管已应答，本进程提示不了，
    /// 不确认，服务端交接给推送。处理失败的帧不走到这里，同样由推送提示。
    ///
    /// 没有 seq 的个人通知引擎不出横幅也不出系统通知（`NotifyCenter` 只提示带 seq 的）：在前台是有意
    /// 不响（收件箱里看得到），照样确认；在后台本进程提示不了，不确认，交给推送。
    ///
    /// 提示台账不在这里记：台账只记真提示了的和有意静默的，由提示决策点记（`NotifyCenter`）。
    pub(super) fn confirm_delivered(&self, mut due: Vec<Delivery>) {
        let Some(delivery) = &self.delivery else {
            return;
        };
        // shortcut: 提示决策读提示面与这里之间隔着它自己的几次本地读；这段里从「推送负责」变成
        // 「本进程负责」只在回到前台或刚接上展示方时发生，那一条不出横幅也不交接。要消除就得让决策点
        // 把它读到的提示面交回来。
        let surface = delivery.reach.alert_surface();
        if surface.is_none() {
            return;
        }
        if surface != Some(AlertSurface::InApp) {
            due.retain_mut(|item| {
                item.message_ids.clear();
                item.seq > 0
            });
        }
        if !due.is_empty() {
            delivery.acks.confirm(due);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/dispatcher/delivery/tests.rs"]
mod tests;
