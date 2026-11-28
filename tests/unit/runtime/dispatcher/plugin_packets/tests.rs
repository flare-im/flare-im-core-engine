use std::collections::HashMap;

use serde_json::json;

use super::*;

const NOW: u64 = 1_730_000_000_000;

fn realtime_packet(payload: &[u8], expires_at_ms: u64) -> CapabilityPacket {
    CapabilityPacket {
        capability_id: "plugin.call".into(),
        packet_type: "call.snapshot".into(),
        version: "1".into(),
        payload: payload.to_vec(),
        attributes: HashMap::from([
            ("conversation_id".into(), "conv-1".into()),
            ("plugin_id".into(), "plugin.call".into()),
            ("delivery_id".into(), "d-1".into()),
            ("expires_at_ms".into(), expires_at_ms.to_string()),
        ]),
        correlation_id: Some("d-1".into()),
    }
}

#[test]
fn a_live_realtime_packet_becomes_the_typed_event() {
    let packet = realtime_packet(br#"{"callId":"c-1","version":3}"#, NOW + 60_000);
    let Ok(realtime) = classify(packet, NOW) else {
        panic!("live packet must be delivered");
    };
    assert_eq!(
        *realtime,
        PluginRealtime {
            plugin_id: "plugin.call".into(),
            packet_type: "call.snapshot".into(),
            conversation_id: "conv-1".into(),
            payload: json!({"callId": "c-1", "version": 3})
                .as_object()
                .cloned()
                .unwrap(),
            delivery_id: "d-1".into(),
            expires_at_ms: NOW + 60_000,
        }
    );
}

#[test]
fn an_expired_realtime_packet_is_dropped() {
    assert_eq!(
        classify(realtime_packet(br#"{"callId":"c-1"}"#, NOW - 1), NOW),
        Err(Dropped::Expired)
    );
    // Still live at the expiry millisecond itself.
    assert!(classify(realtime_packet(br#"{"callId":"c-1"}"#, NOW), NOW).is_ok());
}

#[test]
fn a_payload_that_is_not_a_json_object_is_dropped() {
    for payload in [
        &br#"[1,2]"#[..],
        b"\"text\"",
        b"42",
        b"null",
        b"not json",
        b"",
    ] {
        assert_eq!(
            classify(realtime_packet(payload, NOW + 1_000), NOW),
            Err(Dropped::Malformed("payload is not a JSON object")),
            "payload {:?}",
            String::from_utf8_lossy(payload)
        );
    }
}

#[test]
fn a_realtime_packet_without_expiry_or_conversation_is_dropped() {
    let mut packet = realtime_packet(b"{}", NOW + 1_000);
    packet.attributes.remove("expires_at_ms");
    assert_eq!(
        classify(packet, NOW),
        Err(Dropped::Malformed("expires_at_ms"))
    );
    let mut packet = realtime_packet(b"{}", NOW + 1_000);
    packet.attributes.remove("conversation_id");
    assert_eq!(
        classify(packet, NOW),
        Err(Dropped::Malformed("conversation id"))
    );
}

#[test]
fn the_delivery_id_falls_back_to_the_correlation_id() {
    let mut packet = realtime_packet(b"{}", NOW + 1_000);
    packet.attributes.remove("delivery_id");
    packet.correlation_id = Some("d-9".into());
    let Ok(realtime) = classify(packet, NOW) else {
        panic!("packet must be delivered");
    };
    assert_eq!(realtime.delivery_id, "d-9");
}
