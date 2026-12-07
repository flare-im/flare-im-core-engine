use std::sync::Arc;

use flare_im_core_protocol_grpc_types::common::{
    ConversationType as ProtoConversationType, Message as ProtoMessage,
};

use super::LocalIdentityRepairService;
use crate::domain::conversation::generate_single_chat_conversation_id;
use crate::domain::conversation::model::ConversationType;
use crate::domain::{Conversation, IMMessage};
use crate::domain::{ConversationReader, ConversationWriter, MessageReader, MessageWriter};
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
async fn repairs_existing_single_chat_rows_without_new_incoming_message() {
    let current_user = "me";
    let peer = "peer";
    let stale_id = peer;
    let canonical_id = generate_single_chat_conversation_id(current_user, peer);
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());

    messages
        .save_one(&single_message("old-server", stale_id, peer, 7))
        .await
        .unwrap();

    let mut canonical = Conversation::from_conversation_id(canonical_id.clone());
    canonical.conversation_type = ConversationType::Single;
    canonical.channel_id = peer.to_string();
    canonical.max_seq = 1;
    conversations.save_one(&canonical).await.unwrap();

    let mut stale = Conversation::from_conversation_id(stale_id.to_string());
    stale.conversation_type = ConversationType::Single;
    stale.channel_id = peer.to_string();
    stale.max_seq = 7;
    stale.unread_count = 3;
    stale.is_pinned = true;
    conversations.save_one(&stale).await.unwrap();

    let service = LocalIdentityRepairService::new(messages.clone(), conversations.clone());
    let report = service
        .repair_account_conversations(current_user)
        .await
        .unwrap();

    assert_eq!(report.scanned_conversations, 2);
    assert_eq!(report.rewritten_conversations, 1);
    assert_eq!(report.moved_messages, 1);
    assert!(
        messages
            .get_by_conversation(stale_id, 0, 20)
            .await
            .unwrap()
            .is_empty()
    );
    let moved = messages
        .get_by_conversation(&canonical_id, 0, 20)
        .await
        .unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].server_id, "old-server");
    assert!(conversations.get(stale_id).await.unwrap().is_none());
    let repaired = conversations
        .get(&canonical_id)
        .await
        .unwrap()
        .expect("canonical conversation");
    assert_eq!(repaired.max_seq, 7);
    assert_eq!(repaired.unread_count, 3);
    assert!(repaired.is_pinned);
}

#[tokio::test]
async fn account_repair_persists_missing_channels_and_can_be_repeated() {
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());
    let group_id = "2AGROUPCIDVALUE01";
    conversations
        .save_one(&Conversation {
            conversation_id: group_id.into(),
            conversation_type: ConversationType::Group,
            ..Default::default()
        })
        .await
        .unwrap();

    let service = LocalIdentityRepairService::new(messages, conversations.clone());
    let report = service.repair_account_conversations("me").await.unwrap();
    assert_eq!(report.repaired_channels, 1);
    assert_eq!(
        conversations
            .get(group_id)
            .await
            .unwrap()
            .unwrap()
            .channel_id,
        group_id
    );
    assert!(
        !service
            .repair_account_conversations("me")
            .await
            .unwrap()
            .has_changes()
    );
}
