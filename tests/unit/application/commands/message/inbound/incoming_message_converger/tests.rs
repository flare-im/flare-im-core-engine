use super::*;
use std::sync::Arc;

use flare_im_core_protocol_grpc_types::common::{
    ConversationType as ProtoConversationType, Message as ProtoMessage,
};

use crate::domain::conversation::generate_single_chat_conversation_id;
use crate::domain::conversation::model::ConversationType;
use crate::domain::message::model::MessageStatus;
use crate::domain::{Conversation, IMMessage};
use crate::domain::{ConversationReader, ConversationWriter, MessageReader, MessageWriter};
use crate::events::EventBus;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};

fn single_message(server_id: &str, conversation_id: &str, peer: &str, seq: u64) -> IMMessage {
    IMMessage::try_from(ProtoMessage {
        server_id: server_id.to_string(),
        conversation_id: conversation_id.to_string(),
        client_msg_id: format!("client-{server_id}"),
        sender_id: peer.to_string(),
        conversation_seq: seq,
        conversation_type: ProtoConversationType::Single as i32,
        channel_id: peer.to_string(),
        created_at: 1_000 + seq as i64,
        ..Default::default()
    })
    .unwrap()
}

#[tokio::test]
async fn terminal_snapshots_in_one_batch_reach_consumers_only_once() {
    let mut original = IMMessage::try_from(ProtoMessage {
        server_id: "m".into(),
        conversation_id: "c".into(),
        conversation_type: ProtoConversationType::Group as i32,
        ..Default::default()
    })
    .unwrap();
    original.encoded_content = crate::content::ContentBuilder::text("private")
        .build()
        .encode();
    let mut purged = original.clone();
    purged.retention_state = Some(
        flare_im_core_protocol_grpc_types::common::MessageRetentionState {
            lifecycle: 5,
            content_visibility: 4,
            ..Default::default()
        },
    );
    let messages = Arc::new(MemoryMessageStore::new());
    let converger = IncomingMessageConverger::new(
        crate::infrastructure::protocol::wire::send_ack::synthetic_ack_from_incoming,
        messages,
        Arc::new(MemoryConversationStore::new()),
        EventBus::new(),
        None,
    );
    let output = converger
        .converge_messages("me", vec![purged, original], InboundSource::SyncReplay)
        .await
        .unwrap();
    assert_eq!(output.len(), 1);
    assert!(output[0].encoded_content.is_empty());
    assert_eq!(output[0].retention_state.as_ref().unwrap().lifecycle, 5);
}

#[tokio::test]
async fn canonicalizes_single_chat_messages_and_migrates_existing_local_rows() {
    let current_user = "me";
    let peer = "peer";
    let canonical = generate_single_chat_conversation_id(current_user, peer);
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());

    let old_message = single_message("old-server", peer, peer, 1);
    messages.save_one(&old_message).await.unwrap();

    let mut old_conversation = Conversation::from_conversation_id(peer.to_string());
    old_conversation.conversation_type = ConversationType::Single;
    old_conversation.channel_id = peer.to_string();
    old_conversation.max_seq = 1;
    conversations.save_one(&old_conversation).await.unwrap();

    let converger = IncomingMessageConverger::new(
        crate::infrastructure::protocol::wire::send_ack::synthetic_ack_from_incoming,
        messages.clone(),
        conversations.clone(),
        EventBus::new(),
        None,
    );
    let incoming = single_message("new-server", peer, peer, 2);
    let fresh = converger
        .converge_messages(current_user, vec![incoming], InboundSource::SyncReplay)
        .await
        .unwrap();

    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].conversation_id, canonical);
    assert_eq!(fresh[0].channel_id, peer);

    let moved = messages
        .get_by_conversation(&canonical, 0, 20)
        .await
        .unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].server_id, "old-server");
    assert!(
        messages
            .get_by_conversation(peer, 0, 20)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(conversations.get(peer).await.unwrap().is_none());
    assert!(conversations.get(&canonical).await.unwrap().is_some());
}

#[tokio::test]
async fn an_unprojected_stored_message_refreshes_status_and_stays_replayable() {
    let current_user = "me";
    let peer = "peer";
    let conversation_id = generate_single_chat_conversation_id(current_user, peer);
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());

    let mut local = single_message("server-1", &conversation_id, peer, 7);
    local.status = MessageStatus::Created;
    messages.save_one(&local).await.unwrap();

    let mut incoming = single_message("server-1", &conversation_id, peer, 7);
    incoming.status = MessageStatus::Created;
    let converger = IncomingMessageConverger::new(
        crate::infrastructure::protocol::wire::send_ack::synthetic_ack_from_incoming,
        messages.clone(),
        conversations,
        EventBus::new(),
        None,
    );

    let fresh = converger
        .converge_messages(current_user, vec![incoming], InboundSource::SyncReplay)
        .await
        .unwrap();

    assert_eq!(fresh.len(), 1, "stored alone does not mean projected");
    let stored = messages
        .get_by_message_ids(&["server-1".to_string()])
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].status, MessageStatus::Sent);
}

#[tokio::test]
async fn projected_duplicate_applies_redaction_without_receiving_or_unreading_again() {
    let conversation_id = generate_single_chat_conversation_id("me", "peer");
    let conversations = Arc::new(MemoryConversationStore::new());
    let messages = Arc::new(MemoryMessageStore::with_conversations(
        conversations.clone(),
    ));
    let mut local = single_message("server", &conversation_id, "peer", 7);
    local.encoded_content = crate::content::ContentBuilder::text("private")
        .build()
        .encode();
    local.is_read = true;
    messages.save_one(&local).await.unwrap();
    conversations
        .save_one(&Conversation {
            conversation_id: conversation_id.clone(),
            last_read_seq: 7,
            max_seq: 9,
            unread_count: 2,
            last_message_id: Some("server".into()),
            last_message_preview: Some("private".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let converger = IncomingMessageConverger::new(
        crate::infrastructure::protocol::wire::send_ack::synthetic_ack_from_incoming,
        messages.clone(),
        conversations.clone(),
        bus,
        None,
    );
    let mut snapshot = local.clone();
    snapshot.is_read = false;
    snapshot.encoded_content.clear();
    snapshot.retention_state = Some(
        flare_im_core_protocol_grpc_types::common::MessageRetentionState {
            lifecycle: flare_im_core_protocol_grpc_types::common::MessageRetentionLifecycle::Expired
                as i32,
            content_visibility:
                flare_im_core_protocol_grpc_types::common::ContentVisibility::Redacted as i32,
            ..Default::default()
        },
    );
    assert!(
        converger
            .converge_messages("me", vec![snapshot.clone()], InboundSource::SyncReplay)
            .await
            .unwrap()
            .is_empty()
    );
    let stored = messages.get("server").await.unwrap().unwrap();
    assert!(stored.encoded_content.is_empty());
    assert!(stored.is_read);
    assert_eq!(stored.retention_state, snapshot.retention_state);
    let conversation = conversations.get(&conversation_id).await.unwrap().unwrap();
    assert_eq!(conversation.unread_count, 2);
    assert!(conversation.last_message_preview.is_none());
    assert!(matches!(
        tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .unwrap(),
        Ok(crate::events::SdkEvent::Conversation(
            crate::events::ConversationEvent::Synced { .. }
        ))
    ));
    assert!(
        converger
            .converge_messages("me", vec![local], InboundSource::SyncReplay)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        messages
            .get("server")
            .await
            .unwrap()
            .unwrap()
            .encoded_content
            .is_empty()
    );
}
