use super::*;
use crate::content::ContentBuilder;
use flare_im_core_protocol_grpc_types::common::Message;

fn message() -> IMMessage {
    IMMessage::try_from(Message {
        conversation_id: "conv-1".to_string(),
        server_id: "server-1".to_string(),
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn rejects_oversized_encoded_content_before_decoding() {
    let mut message = message();
    message.encoded_content = vec![0; 1024 * 1024 + 1];

    let err = validate_outbound_message(&message).expect_err("oversized encoded content must fail");

    assert_eq!(err.code(), Some(ErrorCode::ResourceExhausted));
}

#[test]
fn rejects_too_many_attributes() {
    let mut message = message();
    for index in 0..65 {
        message
            .attributes
            .insert(format!("key-{index}"), "value".to_string());
    }

    let err = validate_outbound_message(&message).expect_err("too many attributes must fail");

    assert_eq!(err.code(), Some(ErrorCode::ResourceExhausted));
}

#[test]
fn rejects_executable_link_card_url() {
    let mut message = message();
    message.encoded_content = ContentBuilder::link_card("javascript:alert(1)")
        .build()
        .encode();

    let err = validate_outbound_message(&message).expect_err("unsafe link card url must fail");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[test]
fn accepts_https_link_card_url() {
    let mut message = message();
    message.encoded_content = ContentBuilder::link_card("https://flare.test/post")
        .link_card_thumbnail_url("https://flare.test/thumb.png")
        .build()
        .encode();

    validate_outbound_message(&message).expect("https link card url must pass");
}

#[test]
fn rejects_nested_forward_unsafe_content() {
    let unsafe_content = ContentBuilder::link_card("https://flare.test/post")
        .link_card_thumbnail_url("data:text/html,<script></script>")
        .build()
        .inner;
    let mut message = message();
    message.encoded_content = ContentBuilder::forward(
        flare_im_core_protocol_grpc_types::common::ForwardMode::Merged,
        None,
        vec![flare_im_core_protocol_grpc_types::common::ForwardItem {
            content: Some(unsafe_content),
            ..Default::default()
        }],
    )
    .build()
    .encode();

    let err = validate_outbound_message(&message).expect_err("nested unsafe content must fail");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[test]
fn rejects_invalid_outbound_rich_document_even_when_only_wire_bytes_are_present() {
    use flare_im_core_protocol_grpc_types::common::{MessageContent, RichTextContent};
    use prost::Message as _;

    let mut message = message();
    message.encoded_content = MessageContent {
        content: Some(ProtoContent::RichText(RichTextContent {
            content_schema: CONTENT_SCHEMA_RICH_DOC.into(),
            doc_json: "not JSON".into(),
            plain_text: "Fallback".into(),
            ..Default::default()
        })),
    }
    .encode_to_vec();
    let error = validate_outbound_message(&message).expect_err("invalid document must fail");
    assert_eq!(error.code(), Some(ErrorCode::InvalidParameter));
}
