use super::*;
use flare_im_core_protocol_grpc_types::common::message_content::Content;
use flare_im_core_protocol_grpc_types::common::{AppCardContent, Message, TextContent};
use prost::Message as _;

fn card_content() -> MessageContent {
    MessageContent {
            content: Some(Content::AppCard(AppCardContent {
                card_type: crate::domain::content::model::message_elem::PLUGIN_MESSAGE_CARD_TYPE.into(),
                payload: br#"{"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"Poll","payload":{"pollId":"p1"}}"#.to_vec(),
                ..Default::default()
            })),
        }
}
fn text_content(text: &str) -> MessageContent {
    MessageContent {
        content: Some(Content::Text(TextContent {
            text: text.into(),
            ..Default::default()
        })),
    }
}
fn stored(content: MessageContent) -> IMMessage {
    let mut message = IMMessage::try_from(Message {
        server_id: "s1".into(),
        conversation_id: "conv-1".into(),
        conversation_seq: 1,
        content: Some(content.clone()),
        ..Default::default()
    })
    .unwrap();
    message.encoded_content = content.encode_to_vec();
    message
}

#[test]
fn edits_never_make_or_unmake_a_plugin_card() {
    let text = stored(text_content("hello"));
    let card = stored(card_content());
    assert!(!text.is_top_level_plugin_card() && card.is_top_level_plugin_card());
    assert!(inbound_edit_allowed(&text, &text_content("hello!")));
    assert!(
        !inbound_edit_allowed(&text, &card_content()),
        "a text turned into a card"
    );
    assert!(
        !inbound_edit_allowed(&card, &text_content("gone")),
        "a card turned into text"
    );
    assert!(
        !inbound_edit_allowed(&card, &card_content()),
        "a card is not editable"
    );
    // A same-named Custom is not a plugin card.
    let custom = MessageContent {
        content: Some(Content::Custom(
            flare_im_core_protocol_grpc_types::common::CustomContent {
                r#type: crate::domain::content::model::message_elem::PLUGIN_MESSAGE_CARD_TYPE
                    .into(),
                ..Default::default()
            },
        )),
    };
    assert!(inbound_edit_allowed(&text, &custom));
}
