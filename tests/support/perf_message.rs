use flare_im_core_protocol_grpc_types::common::message_content::Content as MessageContentPayload;
use flare_im_core_protocol_grpc_types::common::{
    Message, MessageContent, MessageType, TextContent,
};

pub(super) fn sample_proto_message(seq: u64) -> Message {
    Message {
        server_id: format!("srv-{seq}"),
        conversation_id: "c1".to_string(),
        client_msg_id: format!("cli-{seq}"),
        sender_id: "u1".to_string(),
        source: flare_im_core_protocol_grpc_types::common::MessageSource::User as i32,
        created_at: seq as i64,
        conversation_seq: seq,
        conversation_type: flare_im_core_protocol_grpc_types::common::ConversationType::Single
            as i32,
        message_type: MessageType::Text as i32,
        channel_id: "u2".to_string(),
        content: Some(MessageContent {
            content: Some(MessageContentPayload::Text(TextContent {
                text: "hello from perf baseline".to_string(),
                mentions: Vec::new(),
            })),
        }),
        status: 1,
        ..Default::default()
    }
}
