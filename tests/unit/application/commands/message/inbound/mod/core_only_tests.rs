use super::*;
use crate::domain::MessageKey;
use crate::extension::storage::StoreProvider;
use crate::extension::{generate_group_conversation_id, generate_single_chat_conversation_id};
use crate::infrastructure::persistence::in_memory_im_provider;
use flare_im_core_protocol_grpc_types::common::message_content::Content;
use flare_im_core_protocol_grpc_types::common::{
    ConversationType as ProtoConversationType, ForwardContent, ForwardItem,
    Message as ProtoMessage, MessageContent, QuoteContent, TextContent,
};

const ME: &str = "me";

fn inbound(
    cid: &str,
    kind: ProtoConversationType,
    sender: &str,
    seq: u64,
    content: Content,
) -> IMMessage {
    IMMessage::try_from(ProtoMessage {
        conversation_id: cid.into(),
        conversation_type: kind as i32,
        server_id: format!("{cid}-s{seq}"),
        client_msg_id: format!("{sender}-c{seq}"),
        sender_id: sender.into(),
        conversation_seq: seq,
        content: Some(MessageContent {
            content: Some(content),
        }),
        ..Default::default()
    })
    .unwrap()
}

fn text(value: &str) -> Content {
    Content::Text(TextContent {
        text: value.into(),
        ..Default::default()
    })
}

async fn apply(stores: &StoreProvider, messages: Vec<IMMessage>) {
    let inbound = ApplyInbound::new(
        crate::infrastructure::protocol::wire::send_ack::synthetic_ack_from_incoming,
        &stores.store_ports(),
        &EventBus::new(),
        None,
    );
    let batch = inbound
        .prepare(ME, messages, InboundSource::RealtimePush)
        .await
        .unwrap();
    inbound
        .persist(&batch.durable, ME, InboundSource::RealtimePush)
        .await
        .unwrap();
}

async fn stored(stores: &StoreProvider, cid: &str, sender: &str, seq: u64) -> IMMessage {
    let key = MessageKey {
        conversation_id: cid.into(),
        sender_id: sender.into(),
        client_msg_id: format!("{sender}-c{seq}"),
    };
    stores
        .messages
        .get_by_message_key(&key)
        .await
        .unwrap()
        .expect("stored row")
}

#[tokio::test]
async fn single_chat_text_and_quote_without_profile_provider() {
    let stores = in_memory_im_provider();
    let cid = generate_single_chat_conversation_id(ME, "peer");
    let single = ProtoConversationType::Single;
    let quote = Content::Quote(Box::new(QuoteContent {
        quoted_message_id: format!("{cid}-s1"),
        quoted_sender_id: "peer".into(),
        quoted_text_preview: "hello".into(),
        current_content: Some(Box::new(MessageContent {
            content: Some(text("reply")),
        })),
        ..Default::default()
    }));
    apply(
        &stores,
        vec![
            inbound(&cid, single, "peer", 1, text("hello")),
            inbound(&cid, single, "peer", 2, quote),
        ],
    )
    .await;

    let reply = stored(&stores, &cid, "peer", 2).await;
    assert_eq!(
        reply.reply_to.as_deref(),
        Some(format!("{cid}-s1").as_str())
    );
    let conversation = stores
        .conversations
        .get(&cid)
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(conversation.unread_count, 2);
}

#[tokio::test]
async fn group_text_and_forward_count_unread_once_per_message() {
    let stores = in_memory_im_provider();
    let cid = generate_group_conversation_id("g1");
    let group = ProtoConversationType::Group;
    let forward = Content::Forward(ForwardContent {
        items: vec![ForwardItem {
            content: Some(MessageContent {
                content: Some(text("forwarded")),
            }),
            ..Default::default()
        }],
        ..Default::default()
    });
    let batch = vec![
        inbound(&cid, group, "a", 1, text("hi")),
        inbound(&cid, group, "b", 2, forward),
    ];
    apply(&stores, batch.clone()).await;
    // A replay of the same batch must not count again.
    apply(&stores, batch).await;

    let forwarded = stored(&stores, &cid, "b", 2).await;
    assert!(matches!(
        forwarded.content,
        Some(crate::domain::content::model::message_elem::Elem::Forward(
            _
        ))
    ));
    let conversation = stores
        .conversations
        .get(&cid)
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(conversation.unread_count, 2);
}
