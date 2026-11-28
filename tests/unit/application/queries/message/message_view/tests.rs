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
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.server_id = server_id.to_string();
    message.client_msg_id = server_id.to_string();
    message.conversation_id = conversation_id.to_string();
    message.conversation_type = kind.to_proto_int();
    message.sender_id = sender.to_string();
    message.conversation_seq = server_id.trim_start_matches('s').parse().unwrap_or(1);
    message.created_at = 1_000;
    message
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
