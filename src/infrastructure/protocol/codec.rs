use crate::error::{CoreSdkError, Result};
use crate::infrastructure::protocol::DownlinkPayload;
use flare_im_transport::protocol::flare::core::commands::payload_command::Type as PayloadType;
use flare_proto::common::data_packet::Payload as DataPacketPayload;
use flare_proto::common::{CustomData, DataPacket, Event, EventEnvelope, MessagePush, SyncRes};
use prost::Message;

pub const MAX_DOWNLINK_PAYLOAD_BYTES: usize = 8 * 1024 * 1024;

/// 服务端下行包解码（与 flare-proto 对齐：含 `DataPacket` 封装的同步响应与用户扩展）
pub trait Codec: Send + Sync {
    fn decode_server(&self, payload: &[u8]) -> Result<DownlinkPayload>;
    fn decode_server_payload(&self, payload_type: i32, payload: &[u8]) -> Result<DownlinkPayload> {
        let _ = payload_type;
        self.decode_server(payload)
    }
}

/// Protobuf 编解码实现：按协议约定顺序尝试解码
#[derive(Debug, Clone, Default)]
pub struct ProtobufCodec;

impl Codec for ProtobufCodec {
    fn decode_server(&self, payload: &[u8]) -> Result<DownlinkPayload> {
        ensure_payload_budget(payload)?;
        if let Ok(push) = MessagePush::decode(payload) {
            return Ok(DownlinkPayload::MessagePush(push));
        }
        if let Ok(ev) = Event::decode(payload) {
            return Ok(DownlinkPayload::Event(ev));
        }
        if let Ok(env) = EventEnvelope::decode(payload) {
            return Ok(DownlinkPayload::EventEnvelope(env));
        }
        if let Ok(packet) = DataPacket::decode(payload) {
            match packet.payload {
                Some(DataPacketPayload::SyncResponse(res)) => {
                    return Ok(DownlinkPayload::SyncResp(res));
                }
                Some(DataPacketPayload::UserCustom(c)) => {
                    return Ok(DownlinkPayload::CustomData(c));
                }
                Some(DataPacketPayload::Capability(c)) => {
                    return Ok(DownlinkPayload::Capability(c));
                }
                Some(DataPacketPayload::RealtimeControl(control)) => {
                    return Ok(DownlinkPayload::RealtimeControl(control));
                }
                Some(DataPacketPayload::TenantNotice(notice)) => {
                    return Ok(DownlinkPayload::TenantNotice(notice));
                }
                _ => {}
            }
        }
        if let Ok(data) = CustomData::decode(payload) {
            return Ok(DownlinkPayload::CustomData(data));
        }
        if let Ok(resp) = SyncRes::decode(payload) {
            return Ok(DownlinkPayload::SyncResp(resp));
        }
        Err(CoreSdkError::deserialization_error(
            "payload is not MessagePush, Event, EventEnvelope, DataPacket, CustomData, or SyncRes"
                .to_string(),
        ))
    }

    fn decode_server_payload(&self, payload_type: i32, payload: &[u8]) -> Result<DownlinkPayload> {
        ensure_payload_budget(payload)?;
        if payload_type == PayloadType::Message as i32 {
            return decode_message_payload(payload);
        }
        if payload_type == PayloadType::Event as i32 {
            return decode_event_payload(payload);
        }
        if payload_type == PayloadType::Data as i32 {
            return decode_data_payload(payload);
        }
        Err(CoreSdkError::deserialization_error(format!(
            "unsupported payload type {payload_type}"
        )))
    }
}

fn ensure_payload_budget(payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_DOWNLINK_PAYLOAD_BYTES {
        return Err(CoreSdkError::deserialization_error(format!(
            "downlink payload exceeds {MAX_DOWNLINK_PAYLOAD_BYTES} bytes"
        )));
    }
    Ok(())
}

fn decode_message_payload(payload: &[u8]) -> Result<DownlinkPayload> {
    if let Ok(push) = MessagePush::decode(payload)
        && is_non_empty_message_push(&push)
    {
        return Ok(DownlinkPayload::MessagePush(push));
    }
    if let Ok(env) = EventEnvelope::decode(payload)
        && is_non_empty_event_envelope(&env)
    {
        return Ok(DownlinkPayload::EventEnvelope(env));
    }
    Err(CoreSdkError::deserialization_error(
        "payload type Message is not MessagePush or EventEnvelope".to_string(),
    ))
}

fn decode_event_payload(payload: &[u8]) -> Result<DownlinkPayload> {
    if let Ok(env) = EventEnvelope::decode(payload)
        && is_non_empty_event_envelope(&env)
    {
        return Ok(DownlinkPayload::EventEnvelope(env));
    }
    if let Ok(ev) = Event::decode(payload)
        && is_non_empty_event(&ev)
    {
        return Ok(DownlinkPayload::Event(ev));
    }
    Err(CoreSdkError::deserialization_error(
        "payload type Event is not EventEnvelope or Event".to_string(),
    ))
}

fn decode_data_payload(payload: &[u8]) -> Result<DownlinkPayload> {
    if let Ok(packet) = DataPacket::decode(payload) {
        match packet.payload {
            Some(DataPacketPayload::SyncResponse(res)) => {
                return Ok(DownlinkPayload::SyncResp(res));
            }
            Some(DataPacketPayload::UserCustom(c)) => {
                return Ok(DownlinkPayload::CustomData(c));
            }
            Some(DataPacketPayload::Capability(c)) => {
                return Ok(DownlinkPayload::Capability(c));
            }
            Some(DataPacketPayload::RealtimeControl(control)) => {
                return Ok(DownlinkPayload::RealtimeControl(control));
            }
            Some(DataPacketPayload::TenantNotice(notice)) => {
                return Ok(DownlinkPayload::TenantNotice(notice));
            }
            _ => {}
        }
    }
    if let Ok(data) = CustomData::decode(payload) {
        return Ok(DownlinkPayload::CustomData(data));
    }
    if let Ok(resp) = SyncRes::decode(payload) {
        return Ok(DownlinkPayload::SyncResp(resp));
    }
    Err(CoreSdkError::deserialization_error(
        "payload type Data is not DataPacket, CustomData, or SyncRes".to_string(),
    ))
}

fn is_non_empty_message_push(push: &MessagePush) -> bool {
    !push.messages.is_empty() || !push.notifications.is_empty()
}

fn is_non_empty_event_envelope(env: &EventEnvelope) -> bool {
    !env.events.is_empty()
        || env.max_conversation_seq > 0
        || env.has_more
        || !env.next_cursor.is_empty()
        || !env.window_id.is_empty()
        || env.delivery_mode != 0
        || !env.conversation_id.is_empty()
        || env.min_conversation_seq > 0
        || env.inline_events_truncated
        || !env.attributes.is_empty()
}

fn is_non_empty_event(ev: &Event) -> bool {
    !ev.conversation_id.is_empty()
        || ev.conversation_seq > 0
        || ev.r#type != 0
        || ev.created_at != 0
        || !ev.event_id.is_empty()
        || ev.request_id.is_some()
        || ev.payload.is_some()
}

#[cfg(test)]
#[path = "../../../tests/unit/infrastructure/protocol/codec/tests.rs"]
mod tests;
