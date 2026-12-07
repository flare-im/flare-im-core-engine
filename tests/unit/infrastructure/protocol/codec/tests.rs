use super::*;
use flare_im_core_protocol_grpc_types::common::{
    EventEnvelopeDeliveryMode, EventType, Message, event::Payload as EventPayload,
};
use prost::Message as _;

#[test]
fn realtime_settings_are_classified_as_an_internal_signal() {
    use crate::infrastructure::protocol::wire::realtime::RealtimePayload;
    use flare_im_core_protocol_grpc_types::common::{
        RealtimeControlPacket, UserSettingsChanged, realtime_control_packet,
    };

    let settings = UserSettingsChanged {
        conversation_id: "c1".to_owned(),
        settings_version: 12,
        notify_all: true,
    };
    let packet = DataPacket {
        payload: Some(DataPacketPayload::RealtimeControl(RealtimeControlPacket {
            conversation_id: Some("inbox:u1".to_owned()),
            payload: Some(realtime_control_packet::Payload::Custom(CustomData {
                r#type: "flare.user_settings_changed".to_owned(),
                payload: settings.encode_to_vec(),
                ..Default::default()
            })),
            ..Default::default()
        })),
    };
    let DownlinkPayload::RealtimeControl(control) = ProtobufCodec
        .decode_server_payload(PayloadType::Data as i32, &packet.encode_to_vec())
        .unwrap()
    else {
        panic!("expected a realtime control");
    };
    assert_eq!(control.conversation_id, "inbox:u1");
    let Some(RealtimePayload::UserSettingsChanged(signal)) = control.payload else {
        panic!("settings must stay internal");
    };
    let decoded = signal.decode().unwrap();
    assert_eq!(decoded.conversation_id, "c1");
    assert_eq!(decoded.settings_version, 12);
    assert!(decoded.notify_all);
}

#[test]
fn payload_type_event_decodes_event_envelope_without_message_push_guessing() {
    let envelope = EventEnvelope {
        events: vec![Event {
            conversation_id: "c1".to_string(),
            conversation_seq: 7,
            r#type: EventType::EventMessage as i32,
            created_at: 123,
            event_id: "e1".to_string(),
            request_id: None,
            payload: Some(EventPayload::Message(Message {
                conversation_id: "c1".to_string(),
                conversation_seq: 7,
                client_msg_id: "m1".to_string(),
                ..Default::default()
            })),
        }],
        max_conversation_seq: 7,
        window_id: "w1".to_string(),
        delivery_mode: EventEnvelopeDeliveryMode::Inline as i32,
        conversation_id: "c1".to_string(),
        min_conversation_seq: 7,
        ..Default::default()
    };
    let mut bytes = Vec::new();
    envelope.encode(&mut bytes).unwrap();

    let decoded = ProtobufCodec
        .decode_server_payload(PayloadType::Event as i32, &bytes)
        .unwrap();

    match decoded {
        DownlinkPayload::EventEnvelope(decoded) => {
            assert_eq!(decoded.conversation_id, "c1");
            assert_eq!(decoded.events.len(), 1);
        }
        _ => panic!("event payload must decode as EventEnvelope"),
    }
}

#[test]
fn payload_type_message_decodes_gateway_event_envelope() {
    let envelope = EventEnvelope {
        events: vec![Event {
            conversation_id: "c1".to_string(),
            conversation_seq: 11,
            r#type: EventType::EventMessage as i32,
            created_at: 456,
            event_id: "e2".to_string(),
            request_id: None,
            payload: Some(EventPayload::Message(Message {
                conversation_id: "c1".to_string(),
                conversation_seq: 11,
                client_msg_id: "m2".to_string(),
                ..Default::default()
            })),
        }],
        max_conversation_seq: 11,
        window_id: "w2".to_string(),
        delivery_mode: EventEnvelopeDeliveryMode::Inline as i32,
        conversation_id: "c1".to_string(),
        min_conversation_seq: 11,
        ..Default::default()
    };
    let mut bytes = Vec::new();
    envelope.encode(&mut bytes).unwrap();

    let decoded = ProtobufCodec
        .decode_server_payload(PayloadType::Message as i32, &bytes)
        .unwrap();

    match decoded {
        DownlinkPayload::EventEnvelope(decoded) => {
            assert_eq!(decoded.conversation_id, "c1");
            assert_eq!(decoded.events.len(), 1);
        }
        _ => panic!("gateway message payload must decode as EventEnvelope"),
    }
}

#[test]
fn payload_type_message_rejects_data_packet() {
    let packet = DataPacket {
        payload: Some(DataPacketPayload::UserCustom(CustomData {
            r#type: "typing".to_string(),
            payload: vec![1, 2, 3],
            attributes: Default::default(),
        })),
    };
    let mut bytes = Vec::new();
    packet.encode(&mut bytes).unwrap();

    let err = match ProtobufCodec.decode_server_payload(PayloadType::Message as i32, &bytes) {
        Ok(_) => panic!("message payload must not guess data packets"),
        Err(err) => err,
    };

    assert!(err.to_string().contains("payload type Message"));
}

#[test]
fn unknown_payload_type_is_rejected_without_guessing() {
    let push = MessagePush {
        messages: vec![Message {
            conversation_id: "c1".to_string(),
            conversation_seq: 1,
            client_msg_id: "m1".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut bytes = Vec::new();
    push.encode(&mut bytes).unwrap();

    let err = match ProtobufCodec.decode_server_payload(99, &bytes) {
        Ok(_) => panic!("unknown payload type must not fall back to guessing"),
        Err(err) => err,
    };

    assert!(err.to_string().contains("unsupported payload type 99"));
}

#[test]
fn oversized_downlink_payload_is_rejected_before_decode() {
    let bytes = vec![0; MAX_DOWNLINK_PAYLOAD_BYTES + 1];

    let err = match ProtobufCodec.decode_server_payload(PayloadType::Data as i32, &bytes) {
        Ok(_) => panic!("oversized payload must be rejected"),
        Err(err) => err,
    };

    assert!(
        err.to_string()
            .contains("downlink payload exceeds 8388608 bytes")
    );
}
