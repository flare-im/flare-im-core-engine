//! Storage contract samples any account backend runs through the public store traits.
//! A third-party backend passes when its observations equal the built-in ones.
use flare_im_core_engine::{
    model::{Conversation, IMMessage, MessageKey},
    storage::StoreProvider,
};
use flare_im_core_protocol_grpc_types::common::{
    Message as ProtoMessage, MessageContent, TextContent, message_content::Content,
};

pub const CID: &str = "group-contract";

fn inbound(seq: u64) -> IMMessage {
    IMMessage::try_from(ProtoMessage {
        conversation_id: CID.into(),
        server_id: format!("contract-s{seq}"),
        client_msg_id: format!("contract-c{seq}"),
        sender_id: "peer".into(),
        conversation_seq: seq,
        content: Some(MessageContent {
            content: Some(Content::Text(TextContent {
                text: format!("message {seq}"),
                ..Default::default()
            })),
        }),
        ..Default::default()
    })
    .unwrap()
}

fn ids(rows: &[IMMessage]) -> Vec<String> {
    rows.iter().map(|m| m.client_msg_id.clone()).collect()
}

/// What a backend answered, in a form two backends can be compared on.
#[derive(Debug, PartialEq, Eq)]
pub struct Observed {
    pub latest_page: Vec<String>,
    pub older_page: Vec<String>,
    pub newer_page: Vec<String>,
    pub by_key: Option<(String, u64)>,
    pub unread_and_read: (u32, u64),
    pub unread_after_read: (u32, u64),
}

pub async fn run(stores: &StoreProvider) -> Observed {
    // Summary and unread come first: once message rows exist, a backend may already own
    // the summary through its projection receipt (SQLite stages it with the rows), and a
    // later summary cannot override that. Core flows always go through the projection.
    let conversation = Conversation {
        conversation_id: CID.into(),
        max_seq: 5,
        unread_count: 5,
        ..Default::default()
    };
    stores.conversations.save_one(&conversation).await.unwrap();
    let read = |c: Option<Conversation>| {
        let c = c.expect("conversation");
        (c.unread_count, c.last_read_seq)
    };
    let unread_and_read = read(stores.conversations.get(CID).await.unwrap());
    stores.conversations.update_unread(CID, 2, 3).await.unwrap();
    let unread_after_read = read(stores.conversations.get(CID).await.unwrap());

    let messages: Vec<_> = (1..=5).map(inbound).collect();
    stores.messages.save_batch(&messages).await.unwrap();
    // A replayed row converges on the same message.
    stores.messages.save_batch(&messages[2..3]).await.unwrap();

    let latest = stores
        .messages
        .get_by_conversation(CID, 0, 2)
        .await
        .unwrap();
    let oldest_seen = latest.iter().map(|m| m.conversation_seq).min().unwrap();
    let older = stores
        .messages
        .get_by_conversation(CID, oldest_seen, 2)
        .await
        .unwrap();
    let newer = stores
        .messages
        .get_by_conversation_after(CID, 2, 10)
        .await
        .unwrap();
    let key = MessageKey {
        conversation_id: CID.into(),
        sender_id: "peer".into(),
        client_msg_id: "contract-c3".into(),
    };
    let by_key = stores
        .messages
        .get_by_message_key(&key)
        .await
        .unwrap()
        .map(|m| (m.server_id, m.conversation_seq));

    Observed {
        latest_page: ids(&latest),
        older_page: ids(&older),
        newer_page: ids(&newer),
        by_key,
        unread_and_read,
        unread_after_read,
    }
}

#[tokio::test]
async fn a_host_transaction_controls_when_the_cache_publishes_an_outgoing_write() {
    use flare_im_core_engine::storage::{
        PendingSendVo,
        cache::{OutgoingPersistence, in_memory_cache},
    };
    use flare_im_core_engine::{CoreSdkError, Result};

    struct HostTransaction {
        accepts_write: bool,
    }

    #[async_trait::async_trait]
    impl OutgoingPersistence for HostTransaction {
        async fn commit(
            &self,
            message: IMMessage,
            summary: Conversation,
            pending: Option<PendingSendVo>,
        ) -> Result<()> {
            assert_eq!(summary.conversation_id, message.conversation_id);
            assert_eq!(pending.unwrap().client_msg_id, message.client_msg_id);
            if self.accepts_write {
                Ok(())
            } else {
                Err(CoreSdkError::system("test transaction rejected"))
            }
        }
    }

    let cache = in_memory_cache();
    let mut message = inbound(0);
    message.server_id.clone_from(&message.client_msg_id);
    message.local_state.is_local = true;
    let pending = PendingSendVo {
        client_msg_id: message.client_msg_id.clone(),
        conversation_id: message.conversation_id.clone(),
        message: message.clone(),
        enqueued_at_ms: 1,
    };
    let reject = HostTransaction {
        accepts_write: false,
    };
    assert!(
        cache
            .outgoing
            .commit_through(&message, Some(&pending), &reject)
            .await
            .is_err()
    );
    assert!(
        cache
            .messages
            .get(&message.server_id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(cache.conversations.get(CID).await.unwrap().is_none());
    assert!(cache.pending_reader.list().await.unwrap().is_empty());

    let accept = HostTransaction {
        accepts_write: true,
    };
    assert!(
        cache
            .outgoing
            .commit_through(&message, Some(&pending), &accept)
            .await
            .unwrap()
    );
    assert!(
        cache
            .messages
            .get(&message.server_id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(cache.conversations.get(CID).await.unwrap().is_some());
    assert_eq!(cache.pending_reader.list().await.unwrap().len(), 1);
}
