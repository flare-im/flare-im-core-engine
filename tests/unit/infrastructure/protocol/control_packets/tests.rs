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
