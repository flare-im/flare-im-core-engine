pub(crate) mod cursor;
mod runtime;

pub use runtime::*;

#[derive(Clone, Copy)]
pub(crate) struct SyncRecordCodec {
    pub incoming_ack: fn(&crate::domain::IMMessage) -> crate::domain::SendAck,
    pub message_content: fn(&flare_im_core_protocol_grpc_types::common::MessageContent) -> Vec<u8>,
    pub message_delete:
        fn(&flare_im_core_protocol_grpc_types::common::MessageDeleteEvent) -> Vec<u8>,
    pub event: fn(&flare_im_core_protocol_grpc_types::common::Event) -> Vec<u8>,
}
