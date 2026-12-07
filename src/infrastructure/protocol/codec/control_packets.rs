//! 上行控制包：已读回执（`Ack.Read`）与输入状态（`RealtimeControlPacket.Typing`）。

use flare_im_core_protocol_grpc_types::common::{
    Ack, ReadAck, RealtimeControlPacket, TypingStatePacket, ack::Payload as AckPayload,
    realtime_control_packet::Payload as RealtimeControlPayload,
};

use crate::error::{CoreSdkError, ErrorCode, Result};

pub(crate) fn typing_realtime_control_packet(
    conversation_id: &str,
    user_id: &str,
    device_id: &str,
    typing: bool,
) -> Result<RealtimeControlPacket> {
    let conversation_id = conversation_id.trim();
    if conversation_id.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "conversation_id must not be empty",
        ));
    }
    let device_id = device_id.trim();
    if device_id.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "typing device_id must not be empty",
        ));
    }
    Ok(RealtimeControlPacket {
        control_type: "typing".to_string(),
        conversation_id: Some(conversation_id.to_string()),
        correlation_id: None,
        attributes: Default::default(),
        payload: Some(RealtimeControlPayload::Typing(TypingStatePacket {
            conversation_id: conversation_id.to_string(),
            user_id: user_id.to_string(),
            typing,
            device_id: Some(device_id.to_string()),
            occurred_at: Some(flare_im_transport::wall_clock_ms() as i64),
        })),
    })
}

pub(crate) fn read_ack_packet(
    device_id: &str,
    conversation_id: &str,
    read_seq: u64,
) -> Result<Ack> {
    let conversation_id = conversation_id.trim();
    if conversation_id.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "conversation_id must not be empty",
        ));
    }
    if read_seq == 0 {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "read_seq must be greater than 0",
        ));
    }
    let device_id = device_id.trim();
    if device_id.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "read ack device_id must not be empty",
        ));
    }
    let ack_id = format!("read:{conversation_id}:{read_seq}");
    Ok(Ack {
        ack_id: Some(ack_id.clone()),
        ack_at: Some(flare_im_transport::wall_clock_ms() as i64),
        payload: Some(AckPayload::Read(ReadAck {
            conversation_id: conversation_id.to_string(),
            read_seq,
            device_id: Some(device_id.to_string()),
            ack_id: Some(ack_id),
        })),
    })
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/protocol/codec/control_packets/tests.rs"]
mod tests;
