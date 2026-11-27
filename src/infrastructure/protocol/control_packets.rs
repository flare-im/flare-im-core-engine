//! 上行控制包：已读回执（`Ack.Read`）与输入状态（`RealtimeControlPacket.Typing`）。

use flare_proto::common::{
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
            occurred_at: Some(crate::domain::util::now_millis() as i64),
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
        ack_at: Some(crate::domain::util::now_millis() as i64),
        payload: Some(AckPayload::Read(ReadAck {
            conversation_id: conversation_id.to_string(),
            read_seq,
            device_id: Some(device_id.to_string()),
            ack_id: Some(ack_id),
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_realtime_control_packet_includes_current_device_id() {
        let packet = typing_realtime_control_packet("conv-a", "alice", "device-a", true).unwrap();

        assert_eq!(packet.control_type, "typing");
        assert_eq!(packet.conversation_id.as_deref(), Some("conv-a"));
        let Some(RealtimeControlPayload::Typing(payload)) = packet.payload else {
            panic!("typing payload expected");
        };
        assert_eq!(payload.conversation_id, "conv-a");
        assert_eq!(payload.user_id, "alice");
        assert!(payload.typing);
        assert_eq!(payload.device_id.as_deref(), Some("device-a"));
        assert!(payload.occurred_at.is_some());
    }
    #[test]
    fn typing_realtime_control_packet_requires_device_id() {
        let err = typing_realtime_control_packet("conv-a", "alice", " ", true)
            .expect_err("device id is required");

        assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
    }
    #[test]
    fn read_ack_packet_includes_current_device_id() {
        let ack = read_ack_packet("device-a", "conv-a", 42).unwrap();

        assert_eq!(ack.ack_id.as_deref(), Some("read:conv-a:42"));
        assert!(ack.ack_at.is_some());
        let Some(AckPayload::Read(payload)) = ack.payload else {
            panic!("read ack payload expected");
        };
        assert_eq!(payload.conversation_id, "conv-a");
        assert_eq!(payload.read_seq, 42);
        assert_eq!(payload.device_id.as_deref(), Some("device-a"));
        assert_eq!(payload.ack_id.as_deref(), Some("read:conv-a:42"));
    }
    #[test]
    fn read_ack_packet_rejects_empty_device_id() {
        let err = read_ack_packet(" ", "conv-a", 42).expect_err("device id is required");

        assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
    }
    #[test]
    fn read_ack_packet_rejects_zero_read_seq() {
        let err = read_ack_packet("device-a", "conv-a", 0).expect_err("read seq is required");

        assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
    }
}
