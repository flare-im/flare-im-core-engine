use std::sync::Arc;

use super::MessageViewAssembler;
use crate::domain::IMMessage;
use crate::domain::conversation::model::ConversationType;
use crate::domain::{
    ConversationWriter, DisplayName, MessageWriter, NameEntity, NameSource,
    ParticipantDisplaySnapshot, UserProfile, UserWriter,
};
use crate::infrastructure::persistence::MemoryUserProfileStore;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};

fn message(
    server_id: &str,
    conversation_id: &str,
    kind: ConversationType,
    sender: &str,
) -> IMMessage {
    IMMessage {
        server_id: server_id.to_string(),
        client_msg_id: server_id.to_string(),
        conversation_id: conversation_id.to_string(),
        conversation_type: kind,
        sender_id: sender.to_string(),
        conversation_seq: server_id.trim_start_matches('s').parse().unwrap_or(1),
        created_at: 1_000,
        ..Default::default()
    }
}

async fn assembler(
    messages: &[IMMessage],
    profiles: &[UserProfile],
) -> (MessageViewAssembler, Arc<MemoryConversationStore>) {
    let store = Arc::new(MemoryMessageStore::new());
    store.save_batch(messages).await.unwrap();
    let cache = Arc::new(MemoryUserProfileStore::new());
    cache.save_batch(profiles).await.unwrap();
    let conversations = Arc::new(MemoryConversationStore::new());
    let assembler =
        MessageViewAssembler::new(store, cache).with_member_names(conversations.clone());
    (assembler, conversations)
}

#[tokio::test]
async fn authoritative_history_floor_hides_cached_reads_without_hiding_pending_messages() {
    let old = message("s1", "2A_g", ConversationType::Group, "u2");
    let new = message("s2", "2A_g", ConversationType::Group, "u2");
    let mut pending = message("pending", "2A_g", ConversationType::Group, "u1");
    pending.conversation_seq = 0;
    let (assembler, conversations) = assembler(&[old, new, pending], &[]).await;
    conversations
        .save_one(&crate::domain::Conversation {
            conversation_id: "2A_g".into(),
            conversation_type: ConversationType::Group,
            visible_after_seq: 1,
            ..Default::default()
        })
        .await
        .unwrap();

    assert!(assembler.get("s1").await.unwrap().is_none());
    assert!(assembler.get_raw("s1").await.unwrap().is_none());
    let listed = assembler.list("2A_g", 0, 10).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|row| row.conversation_seq == 0));
    let newer = assembler.list_after("2A_g", 0, 1).await.unwrap();
    assert_eq!(newer[0].conversation_seq, 2);
    let search = assembler
        .search_by_query(&Default::default())
        .await
        .unwrap();
    assert!(search.iter().all(|row| row.conversation_seq != 1));
}

/// 身份缓存里有这个人但没有名字时，不把 id 写进旧字段盖掉发送时快照。
#[tokio::test]
async fn a_cached_profile_without_a_name_does_not_cover_the_send_time_snapshot() {
    let mut snapshot = message("s1", "1A_c", ConversationType::Single, "u2");
    snapshot.sender_name = "Bob at send time".to_string();
    let (assembler, _) = assembler(&[snapshot], &[UserProfile::new("u2")]).await;

    let view = assembler.get("s1").await.unwrap().expect("message");
    assert_eq!(view.sender_display_name, "", "an id is not a display name");
    assert_eq!(
        view.sender,
        DisplayName::named("Bob at send time", NameSource::Snapshot)
    );
}

/// 发送方不带头像快照，读消息时用身份缓存里的头像；缓存没有头像时保留快照。
#[tokio::test]
async fn a_cached_profile_avatar_reaches_the_message_sender() {
    let cached = message("s1", "2A_g", ConversationType::Group, "u2");
    let mut snapshot = message("s2", "2A_g", ConversationType::Group, "u3");
    snapshot.sender_avatar = "https://cdn.test/u3-at-send.png".to_string();
    let (assembler, _) = assembler(
        &[cached, snapshot],
        &[
            UserProfile::new("u2").with_avatar("https://cdn.test/u2.png"),
            UserProfile::new("u3"),
        ],
    )
    .await;

    let view = assembler.get("s1").await.unwrap().expect("message");
    assert_eq!(view.sender_avatar, "https://cdn.test/u2.png");
    let view = assembler.get("s2").await.unwrap().expect("message");
    assert_eq!(view.sender_avatar, "https://cdn.test/u3-at-send.png");
}

#[tokio::test]
async fn group_senders_are_named_by_alias_then_member_nickname_then_profile() {
    let messages = [
        message("s1", "2A_g", ConversationType::Group, "u_a"),
        message("s2", "2A_g", ConversationType::Group, "u_b"),
        message("s3", "2A_g", ConversationType::Group, "u_c9876"),
        message("s4", "1A_c", ConversationType::Single, "u_b"),
    ];
    let (assembler, conversations) = assembler(
        &messages,
        &[
            UserProfile::new("u_a")
                .with_nickname("Ann")
                .with_alias("Annie"),
            UserProfile::new("u_b").with_nickname("Ben"),
        ],
    )
    .await;
    conversations
        .save_member_nicknames(&[
            ParticipantDisplaySnapshot::new("2A_g", "u_a", "Group Ann"),
            ParticipantDisplaySnapshot::new("2A_g", "u_b", "Group Ben"),
            ParticipantDisplaySnapshot::new("1A_c", "u_b", "Not used in a single chat"),
        ])
        .await
        .unwrap();

    let group = assembler.list("2A_g", 0, 20).await.unwrap();
    let sender_of = |list: &[IMMessage], id: &str| {
        list.iter()
            .find(|m| m.server_id == id)
            .map(|m| m.sender.clone())
            .expect("projected sender")
    };
    assert_eq!(
        sender_of(&group, "s1"),
        DisplayName::named("Annie", NameSource::Alias)
    );
    assert_eq!(
        sender_of(&group, "s2"),
        DisplayName::named("Group Ben", NameSource::MemberNickname)
    );
    assert_eq!(
        sender_of(&group, "s3"),
        DisplayName::unnamed(NameEntity::Person, "u_c9876")
    );
    let single = assembler.list("1A_c", 0, 20).await.unwrap();
    assert_eq!(
        sender_of(&single, "s4"),
        DisplayName::named("Ben", NameSource::Profile)
    );
}

#[tokio::test]
async fn ordinary_message_reads_use_the_session_conversation_checkpoint() {
    use super::MessageQueries;
    use crate::domain::timeline::model::TimelineSyncScope;
    use crate::domain::{MessageSearchQuery, SyncCursorVo, SyncCursorWriter};

    let (assembler, _) = assembler(
        &[message("s5", "c1", ConversationType::Group, "sender")],
        &[],
    )
    .await;
    let cursors = Arc::new(crate::infrastructure::persistence::MemorySyncCursorStore::new());
    cursors
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "reader".into(),
            conversation_id: TimelineSyncScope::Conversation("c1").checkpoint_key(),
            last_seq: 5,
            synced_at: 123,
        })
        .await
        .unwrap();
    let user = Arc::new(tokio::sync::RwLock::new("reader".into()));
    let session = crate::runtime::session::account_operation(user.clone(), "message", None);
    let queries = MessageQueries::new(Arc::new(assembler), session, cursors);

    assert_eq!(
        queries.get("s5").await.unwrap().freshness.local_version,
        Some(5)
    );
    let empty = queries.list("c1", 1, 10).await.unwrap();
    assert!(empty.value.is_empty());
    assert_eq!(empty.freshness.last_synced_at, Some(123));
    assert!(empty.freshness.first_sync_complete);
    let query = MessageSearchQuery::in_conversation(" c1 ", "no match", 10);
    let search = queries.search_by_query(&query).await.unwrap();
    assert!(search.value.is_empty());
    assert_eq!(search.freshness, empty.freshness);

    let global = MessageSearchQuery::in_conversation(" ", "", 10);
    let search = queries.search_by_query(&global).await.unwrap();
    assert_eq!(search.value.len(), 1);
    assert_eq!(search.freshness, Default::default());

    *user.write().await = "another".into();
    assert_eq!(
        queries.list("c1", 1, 10).await.unwrap().freshness,
        Default::default()
    );
    assert_eq!(
        queries.search_by_query(&query).await.unwrap().freshness,
        Default::default()
    );
}

struct CursorAfterRecall {
    messages: Arc<MemoryMessageStore>,
}

#[async_trait::async_trait]
impl crate::domain::SyncCursorReader for CursorAfterRecall {
    async fn get_conversation_cursor(
        &self,
        user_id: &str,
        conversation_id: &str,
    ) -> crate::Result<Option<crate::domain::SyncCursorVo>> {
        let status = crate::domain::message::model::MessageStatus::Recalled;
        self.messages.update_status("s5", status).await?;
        Ok(Some(crate::domain::SyncCursorVo {
            user_id: user_id.into(),
            conversation_id: conversation_id.into(),
            last_seq: 6,
            synced_at: 123,
        }))
    }

    async fn get_raw(&self, _: &str) -> crate::Result<Option<String>> {
        Ok(None)
    }
}

#[tokio::test]
async fn message_id_reads_cannot_pair_a_pre_recall_row_with_the_recall_checkpoint() {
    let messages = Arc::new(MemoryMessageStore::new());
    let row = message("s5", "c1", ConversationType::Group, "sender");
    let user = Arc::new(tokio::sync::RwLock::new("reader".into()));
    let session = crate::runtime::session::account_operation(user, "message", None);
    let view = Arc::new(MessageViewAssembler::new(
        messages.clone(),
        Arc::new(MemoryUserProfileStore::new()),
    ));
    let queries = super::MessageQueries::new(
        view,
        session,
        Arc::new(CursorAfterRecall {
            messages: messages.clone(),
        }),
    );

    messages
        .save_batch(std::slice::from_ref(&row))
        .await
        .unwrap();
    let projected = queries.get("s5").await.unwrap();
    let status = crate::domain::message::model::MessageStatus::Recalled;
    assert_eq!(projected.freshness.local_version, Some(6));
    assert_eq!(projected.value.unwrap().status, status);

    messages.delete("s5").await.unwrap();
    messages.save_batch(&[row]).await.unwrap();
    let raw = queries.get_raw("s5").await.unwrap();
    assert_eq!(raw.freshness.local_version, Some(6));
    assert_eq!(raw.value.unwrap().status, status);
}
