//! Wire mapping for the device reachability and delivery signals.

use std::time::Duration;

use flare_im_core_protocol::common::{
    Ack, AckBatch, ConversationAck, DeviceAppState, DeviceAttention, DeviceStateReport, ack,
};

use crate::domain::link::model::DeviceLinkState;

/// `DEVICE_STATE` 的载荷。只有前台报注意力：用户在用为 `ATTENTIVE`，空闲为 `IDLE`；后台一律不报。
/// 心跳间隔按整秒报，`None` 报 0（不声明）。
pub(crate) fn device_state_report(
    state: DeviceLinkState,
    idle: bool,
    badge: u32,
    heartbeat_interval: Option<Duration>,
    reported_at_ms: i64,
) -> DeviceStateReport {
    let (app_state, attention) = match state {
        DeviceLinkState::Active if idle => (DeviceAppState::Active, DeviceAttention::Idle),
        DeviceLinkState::Active => (DeviceAppState::Active, DeviceAttention::Attentive),
        DeviceLinkState::Standby => (DeviceAppState::Standby, DeviceAttention::Unspecified),
        DeviceLinkState::Deferred => (DeviceAppState::Deferred, DeviceAttention::Unspecified),
        DeviceLinkState::Parking => (DeviceAppState::Parking, DeviceAttention::Unspecified),
    };
    DeviceStateReport {
        state: app_state as i32,
        attention: attention as i32,
        badge,
        reported_at: reported_at_ms,
        heartbeat_interval_sec: heartbeat_interval.map_or(0, |interval| {
            u32::try_from(interval.as_secs()).unwrap_or(u32::MAX)
        }),
    }
}

pub(crate) fn delivery_position(
    conversation_id: String,
    last_delivered_seq: u64,
    server_msg_ids: Vec<String>,
) -> ConversationAck {
    ConversationAck {
        conversation_id,
        last_delivered_seq,
        server_msg_ids,
        ..Default::default()
    }
}

pub(crate) fn delivery_batch(conversation_acks: Vec<ConversationAck>, now: i64) -> Ack {
    Ack {
        ack_id: None,
        ack_at: Some(now),
        payload: Some(ack::Payload::Batch(AckBatch {
            conversation_acks,
            ..Default::default()
        })),
    }
}
