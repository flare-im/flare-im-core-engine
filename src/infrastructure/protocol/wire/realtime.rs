//! Classify the control envelope at the downlink boundary.

use std::collections::HashMap;

use flare_im_core_protocol_grpc_types::common::{
    CustomData, PresenceHintPacket, RealtimeControlPacket, TypingAggregatePacket,
    TypingStatePacket, realtime_control_packet::Payload,
};

use crate::domain::notification::UserSettingsChange;

const USER_SETTINGS_CHANGED_TYPE: &str = "flare.user_settings_changed";

#[derive(Clone)]
pub struct RealtimeControl {
    pub conversation_id: String,
    pub control_type: String,
    pub attributes: HashMap<String, String>,
    pub payload: Option<RealtimePayload>,
}

#[derive(Clone)]
pub enum RealtimePayload {
    Typing(TypingStatePacket),
    Presence(PresenceHintPacket),
    TypingAggregate(TypingAggregatePacket),
    UserSettingsChanged(UserSettingsSignal),
    Custom {
        event_type: String,
        payload: Vec<u8>,
    },
}

#[derive(Clone)]
pub struct UserSettingsSignal(Vec<u8>);

impl UserSettingsSignal {
    pub(crate) fn decode(self) -> Result<UserSettingsChange, prost::DecodeError> {
        super::notification::decode_user_settings_change(&self.0)
    }
}

impl From<RealtimeControlPacket> for RealtimeControl {
    fn from(packet: RealtimeControlPacket) -> Self {
        let payload = packet.payload.map(|payload| match payload {
            Payload::Typing(typing) => RealtimePayload::Typing(typing),
            Payload::Presence(presence) => RealtimePayload::Presence(presence),
            Payload::TypingAggregate(aggregate) => RealtimePayload::TypingAggregate(aggregate),
            Payload::Custom(CustomData {
                r#type, payload, ..
            }) if r#type == USER_SETTINGS_CHANGED_TYPE => {
                RealtimePayload::UserSettingsChanged(UserSettingsSignal(payload))
            }
            Payload::Custom(CustomData {
                r#type, payload, ..
            }) => RealtimePayload::Custom {
                event_type: r#type,
                payload,
            },
        });
        Self {
            conversation_id: packet.conversation_id.unwrap_or_default(),
            control_type: packet.control_type,
            attributes: packet.attributes,
            payload,
        }
    }
}
