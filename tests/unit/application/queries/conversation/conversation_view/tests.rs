use std::sync::Arc;

use crate::domain::conversation::model::ConversationType;
use crate::domain::{ConversationReader, ConversationWriter};
use crate::infrastructure::persistence::MemoryUserProfileStore;
use crate::infrastructure::persistence::memory_im::MemoryConversationStore;

use super::*;

#[tokio::test]
async fn account_preferences_are_reprojected_without_retaining_display_results() {
    let store = Arc::new(MemoryConversationStore::new());
    let mut conversation: Conversation = serde_json::from_value(serde_json::json!({
        "conversationId": "viewer-projection",
        "conversationType": "group",
        "displayName": "Group",
        "remark": "My label",
        "title": {"kind":"named", "text":"Old projection", "source":"snapshot"},
        "notifyAll": true
    }))
    .unwrap();
    crate::domain::set_notify_all(&mut conversation, true);
    store.save_one(&conversation).await.unwrap();

    let stored = store.get("viewer-projection").await.unwrap().unwrap();
    let stored_json = serde_json::to_value(&stored).unwrap();
    assert!(stored_json.get("title").is_none());
    assert!(stored_json.get("lastSender").is_none());
    assert!(stored_json.get("notifyAll").is_none());
    assert_eq!(stored.account.remark.as_deref(), Some("My label"));

    let assembler = ConversationViewAssembler::new(store, Arc::new(MemoryUserProfileStore::new()));
    let view = assembler.list(false).await.unwrap().pop().unwrap();
    assert_eq!(view.title.text(), Some("My label"));
    assert!(view.last_sender.is_none());
    assert!(view.notify_all);
}

#[tokio::test]
async fn list_projects_latest_message_mutations_without_replacing_summary_watermarks() {
    use crate::domain::MessageWriter;
    use crate::infrastructure::persistence::memory_im::MemoryMessageStore;
    use flare_im_core_protocol::common::{
        Message, MessageContent, TextContent, message_content::Content,
    };
    let conversations = Arc::new(MemoryConversationStore::new());
    let messages = Arc::new(MemoryMessageStore::new());
    conversations
        .save_one(&Conversation {
            conversation_id: "chat-1".into(),
            last_message_id: Some("server-1".into()),
            last_message_preview: Some("original text".into()),
            max_seq: 99,
            unread_count: 3,
            ..Default::default()
        })
        .await
        .unwrap();
    let mut message = crate::domain::IMMessage::try_from(Message {
        server_id: "server-1".into(),
        client_msg_id: "client-1".into(),
        conversation_id: "chat-1".into(),
        conversation_seq: 4,
        content: Some(MessageContent {
            content: Some(Content::Text(TextContent {
                text: "edited text".into(),
                ..Default::default()
            })),
        }),
        ..Default::default()
    })
    .unwrap();
    messages.save_batch(&[message.clone()]).await.unwrap();
    let assembler = ConversationViewAssembler::new(
        conversations.clone(),
        Arc::new(MemoryUserProfileStore::new()),
    )
    .with_message_reader(messages.clone());
    let edited = assembler.list(false).await.unwrap().remove(0);
    assert!(
        edited
            .last_message_preview
            .as_deref()
            .unwrap()
            .contains("edited text")
    );
    assert_eq!(edited.max_seq, 99);
    assert_eq!(edited.unread_count, 3);
    message.is_recalled = true;
    message.status = flare_im_core_protocol::common::MessageStatus::Recalled;
    messages.save_batch(&[message]).await.unwrap();
    let recalled = assembler.list(false).await.unwrap().remove(0);
    let preview = recalled.last_message_preview.unwrap();
    assert!(preview.contains("message.recalled"));
    assert!(!preview.contains("edited text"));
    assert_eq!(recalled.last_message.unwrap().text, preview);
    assert_eq!(
        conversations.get("chat-1").await.unwrap().unwrap().max_seq,
        99
    );
}

#[tokio::test]
async fn list_projects_blank_channel_id_without_writing_the_conversation() {
    let store = Arc::new(MemoryConversationStore::new());
    let profile_reader = Arc::new(MemoryUserProfileStore::new());
    store
        .save_one(&Conversation {
            conversation_id: "2AGROUPCIDVALUE01".to_string(),
            conversation_type: ConversationType::Group,
            channel_id: String::new(),
            display_name: "Group".to_string(),
            ..Default::default()
        })
        .await
        .expect("seed broken local conversation");

    let assembler = ConversationViewAssembler::new(store.clone(), profile_reader);
    let list = assembler.list(false).await.expect("list conversations");

    assert_eq!(list.len(), 1);
    assert_eq!(list[0].channel_id, "2AGROUPCIDVALUE01");

    let persisted = store
        .get("2AGROUPCIDVALUE01")
        .await
        .expect("load stored conversation")
        .expect("conversation exists");
    assert!(persisted.channel_id.is_empty());
}

#[tokio::test]
async fn list_collapses_duplicate_single_summaries_without_mutating_stored_rows() {
    let store = Arc::new(MemoryConversationStore::new());
    let profile_reader = Arc::new(MemoryUserProfileStore::new());
    store
        .save_batch(&[
            Conversation {
                conversation_id: "single-with-draft".to_string(),
                conversation_type: ConversationType::Single,
                business_type: "chat".to_string(),
                channel_id: "peer-1".to_string(),
                last_message_at: Some(200),
                draft: Some("keep this draft".to_string()),
                max_seq: 7,
                unread_count: 1,
                last_read_seq: 2,
                ..Default::default()
            },
            Conversation {
                conversation_id: "single-with-history".to_string(),
                conversation_type: ConversationType::Single,
                business_type: "chat".to_string(),
                channel_id: "peer-1".to_string(),
                last_message_at: Some(300),
                last_message_preview: Some("latest message".to_string()),
                max_seq: 9,
                unread_count: 3,
                last_read_seq: 5,
                is_pinned: true,
                ..Default::default()
            },
            Conversation {
                conversation_id: "another-peer".to_string(),
                conversation_type: ConversationType::Single,
                business_type: "chat".to_string(),
                channel_id: "peer-2".to_string(),
                ..Default::default()
            },
            Conversation {
                conversation_id: "other-business".to_string(),
                conversation_type: ConversationType::Single,
                business_type: "support".to_string(),
                channel_id: "peer-1".to_string(),
                ..Default::default()
            },
        ])
        .await
        .expect("seed duplicate conversation summaries");

    let assembler = ConversationViewAssembler::new(store.clone(), profile_reader);
    let list = assembler.list(false).await.expect("list conversations");

    assert_eq!(list.len(), 3);
    let peer = list
        .iter()
        .find(|conversation| {
            conversation.channel_id == "peer-1" && conversation.business_type == "chat"
        })
        .expect("chat peer summary");
    assert_eq!(peer.conversation_id, "single-with-history");
    assert_eq!(peer.last_message_preview.as_deref(), Some("latest message"));
    assert_eq!(peer.draft.as_deref(), Some("keep this draft"));
    assert_eq!(peer.max_seq, 9);
    assert_eq!(peer.unread_count, 3);
    assert_eq!(peer.last_read_seq, 5);
    assert!(peer.is_pinned);

    let raw = assembler
        .list_raw()
        .await
        .expect("read raw stored summaries");
    assert_eq!(raw.len(), 4, "the display projection must not delete rows");
}

#[tokio::test]
async fn paged_list_does_not_resurface_a_hidden_duplicate_after_cursor() {
    let store = Arc::new(MemoryConversationStore::new());
    let profile_reader = Arc::new(MemoryUserProfileStore::new());
    store
        .save_batch(&[
            Conversation {
                conversation_id: "peer-1-first".to_string(),
                conversation_type: ConversationType::Single,
                business_type: "chat".to_string(),
                channel_id: "peer-1".to_string(),
                last_message_at: Some(300),
                max_seq: 9,
                ..Default::default()
            },
            Conversation {
                conversation_id: "peer-2".to_string(),
                conversation_type: ConversationType::Single,
                business_type: "chat".to_string(),
                channel_id: "peer-2".to_string(),
                last_message_at: Some(200),
                max_seq: 3,
                ..Default::default()
            },
            Conversation {
                conversation_id: "peer-1-duplicate".to_string(),
                conversation_type: ConversationType::Single,
                business_type: "chat".to_string(),
                channel_id: "peer-1".to_string(),
                last_message_at: Some(100),
                max_seq: 2,
                ..Default::default()
            },
        ])
        .await
        .expect("seed duplicate conversation summaries");

    let assembler = ConversationViewAssembler::new(store, profile_reader);
    let next_page = assembler
        .list_paginated(Some("peer-1-first"), Some(20), false)
        .await
        .expect("list after cursor");

    assert_eq!(next_page.len(), 1);
    assert_eq!(next_page[0].conversation_id, "peer-2");
}

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::domain::{ConversationParticipant, MessagePreviewElem};
use crate::domain::{
    DisplayName, NameEntity, NameSource, ParticipantDisplaySnapshot, UserProfile, UserWriter,
};

/// Counts how the assembler reads the identity cache.
#[derive(Default)]
struct CountingProfiles {
    inner: MemoryUserProfileStore,
    gets: AtomicUsize,
    get_manys: AtomicUsize,
}

#[async_trait::async_trait]
impl UserReader for CountingProfiles {
    async fn get(&self, user_id: &str) -> Result<Option<UserProfile>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.get(user_id).await
    }

    async fn get_many(&self, user_ids: &[String]) -> Result<HashMap<String, UserProfile>> {
        self.get_manys.fetch_add(1, Ordering::SeqCst);
        let mut out = HashMap::new();
        for id in user_ids {
            if let Some(profile) = self.inner.get(id).await? {
                out.insert(id.clone(), profile);
            }
        }
        Ok(out)
    }
}

fn member(user_id: &str) -> ConversationParticipant {
    ConversationParticipant {
        user_id: user_id.to_string(),
        ..Default::default()
    }
}

fn last_from(sender: &str, at: u64) -> Option<MessagePreviewElem> {
    Some(MessagePreviewElem {
        message_id: format!("m-{at}"),
        sender_id: sender.to_string(),
        r#type: crate::domain::MessageType::Text,
        text: "hi".to_string(),
        time: at,
    })
}

async fn seeded() -> (Arc<MemoryConversationStore>, Arc<CountingProfiles>) {
    let store = Arc::new(MemoryConversationStore::new());
    let profiles = Arc::new(CountingProfiles::default());
    profiles
        .inner
        .save_batch(&[
            UserProfile::new("u_bob")
                .with_nickname("Bob")
                .with_alias("Bobby"),
            UserProfile::new("u_ann").with_nickname("Ann"),
            UserProfile::new("u_cai").with_nickname("u_cai"),
        ])
        .await
        .unwrap();
    let mut conversations = Vec::new();
    for i in 0..6u64 {
        conversations.push(Conversation {
            conversation_id: format!("1A_single_{i}"),
            conversation_type: ConversationType::Single,
            business_type: format!("fixture_{i}"),
            channel_id: if i % 2 == 0 { "u_bob" } else { "u_cai9876" }.to_string(),
            last_message_at: Some(10 + i),
            last_message: last_from("u_bob", 10 + i),
            last_sender_id: Some("u_bob".to_string()),
            ..Default::default()
        });
    }
    conversations.push(Conversation {
        conversation_id: "2A_group_1".to_string(),
        conversation_type: ConversationType::Group,
        channel_id: "g_1".to_string(),
        display_name: "g_1".to_string(),
        members_count: 4,
        member_preview: vec![
            member("me"),
            member("u_ann"),
            member("u_cai"),
            member("u_dan"),
        ],
        last_message_at: Some(100),
        last_message: last_from("u_dan", 100),
        last_sender_id: Some("u_dan".to_string()),
        ..Default::default()
    });
    store.save_batch(&conversations).await.unwrap();
    (store, profiles)
}

fn me() -> Arc<dyn CurrentUser> {
    Arc::new(tokio::sync::RwLock::new("me".to_string()))
}

/// 会话列表投影名字只读一次身份缓存：N 个会话一次 `get_many`，不逐会话 `get`。
#[tokio::test]
async fn listing_reads_the_identity_cache_once_whatever_the_number_of_conversations() {
    let (store, profiles) = seeded().await;
    let assembler = ConversationViewAssembler::new(store, profiles.clone()).with_current_user(me());
    let list = assembler.list(false).await.unwrap();
    assert_eq!(list.len(), 7);
    assert_eq!(profiles.get_manys.load(Ordering::SeqCst), 1);
    assert_eq!(profiles.gets.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn listed_conversations_carry_projected_titles_and_last_senders() {
    let (store, profiles) = seeded().await;
    store
        .save_member_nicknames(&[ParticipantDisplaySnapshot::new(
            "2A_group_1",
            "u_dan",
            "Dan in group",
        )])
        .await
        .unwrap();
    let assembler = ConversationViewAssembler::new(store, profiles).with_current_user(me());
    let list = assembler.list(false).await.unwrap();
    let by_id = |id: &str| list.iter().find(|c| c.conversation_id == id).unwrap();

    let bob = by_id("1A_single_0");
    assert_eq!(bob.title, DisplayName::named("Bobby", NameSource::Alias));
    assert_eq!(
        bob.last_sender,
        Some(DisplayName::named("Bobby", NameSource::Alias))
    );
    // Legacy fields keep their old values.
    assert_eq!(bob.display_name, "");
    assert_eq!(bob.last_sender_nickname, "Bob");

    let unnamed = by_id("1A_single_1");
    assert_eq!(
        unnamed.title,
        DisplayName::unnamed(NameEntity::Person, "u_cai9876")
    );

    let group = by_id("2A_group_1");
    assert_eq!(
        group.title,
        DisplayName::Members {
            names: vec!["Ann".to_string(), "Dan in group".to_string()],
            total: 4
        },
        "the group name equal to its id is no name; members other than me title it"
    );
    assert_eq!(
        group.last_sender,
        Some(DisplayName::named(
            "Dan in group",
            NameSource::MemberNickname
        ))
    );
    let names: Vec<_> = group
        .member_preview
        .iter()
        .map(|m| m.name.clone())
        .collect();
    assert_eq!(names[1], DisplayName::named("Ann", NameSource::Profile));
    assert_eq!(names[2], DisplayName::unnamed(NameEntity::Person, "u_cai"));
}

/// The legacy `last_sender_nickname` holds a real name or nothing: a cached profile
/// without a name (or named by its id) never writes the id, and a stored id is cleared.
#[tokio::test]
async fn the_legacy_last_sender_field_never_holds_the_sender_id() {
    let store = Arc::new(MemoryConversationStore::new());
    let profiles = Arc::new(CountingProfiles::default());
    profiles
        .inner
        .save_batch(&[
            UserProfile::new("u_nameless").with_avatar("https://a/nameless.png"),
            UserProfile::new("u_cai").with_nickname("u_cai"),
            UserProfile::new("u_bob").with_nickname("Bob"),
        ])
        .await
        .unwrap();
    let single = |id: &str, sender: &str, stored: &str| Conversation {
        conversation_id: id.to_string(),
        conversation_type: ConversationType::Single,
        channel_id: sender.to_string(),
        last_message: last_from(sender, 10),
        last_sender_id: Some(sender.to_string()),
        last_sender_nickname: stored.to_string(),
        ..Default::default()
    };
    store
        .save_batch(&[
            single("1A_nameless", "u_nameless", "Snapshot name"),
            single("1A_by_id", "u_cai", "u_cai"),
            single("1A_uncached", "u_gone", "u_gone"),
            single("1A_named", "u_bob", ""),
        ])
        .await
        .unwrap();

    let assembler = ConversationViewAssembler::new(store, profiles).with_current_user(me());
    let list = assembler.list(false).await.unwrap();
    let by_id = |id: &str| list.iter().find(|c| c.conversation_id == id).unwrap();

    let nameless = by_id("1A_nameless");
    assert_eq!(
        nameless.last_sender_nickname, "Snapshot name",
        "a profile without a name keeps the name the row holds"
    );
    assert_eq!(nameless.last_sender_avatar_url, "https://a/nameless.png");
    assert_eq!(
        by_id("1A_by_id").last_sender_nickname,
        "",
        "a profile name equal to the id is no name"
    );
    assert_eq!(
        by_id("1A_uncached").last_sender_nickname,
        "",
        "a stored id is no name"
    );
    assert_eq!(by_id("1A_named").last_sender_nickname, "Bob");
}

/// Bug 2 (Stage A): NameBook backfills empty single-chat `avatar_url` from local `user_profiles`,
/// preserves explicit conversation avatars and group rows, and reflects subsequent profile updates
/// without stale values.
#[tokio::test]
async fn single_chat_empty_avatar_backfills_from_user_profiles_and_refreshes_on_update() {
    let store = Arc::new(MemoryConversationStore::new());
    let profiles = Arc::new(CountingProfiles::default());
    profiles
        .inner
        .save_batch(&[
            UserProfile::new("peer-1")
                .with_nickname("Peer One")
                .with_avatar("https://cdn.example/avatar-v1.png"),
            UserProfile::new("peer-2")
                .with_nickname("Peer Two")
                .with_avatar("https://cdn.example/peer2.png"),
        ])
        .await
        .unwrap();

    store
        .save_batch(&[
            Conversation {
                conversation_id: "1A_empty".to_string(),
                conversation_type: ConversationType::Single,
                channel_id: "peer-1".to_string(),
                avatar_url: String::new(),
                ..Default::default()
            },
            Conversation {
                conversation_id: "1A_explicit".to_string(),
                conversation_type: ConversationType::Single,
                channel_id: "peer-2".to_string(),
                avatar_url: "https://cdn.example/explicit-conv.png".to_string(),
                ..Default::default()
            },
            Conversation {
                conversation_id: "2A_group".to_string(),
                conversation_type: ConversationType::Group,
                channel_id: "group-1".to_string(),
                avatar_url: String::new(),
                ..Default::default()
            },
        ])
        .await
        .unwrap();

    let assembler = ConversationViewAssembler::new(store.clone(), profiles.clone())
        .with_current_user(me());
    let list = assembler.list(false).await.unwrap();
    let find = |rows: &[ConversationView], id: &str| {
        rows.iter()
            .find(|row| row.conversation_id == id)
            .unwrap()
            .avatar_url
            .clone()
    };
    assert_eq!(
        find(&list, "1A_empty"),
        "https://cdn.example/avatar-v1.png",
        "single chat with empty avatar_url should backfill from local user_profiles"
    );
    assert_eq!(
        find(&list, "1A_explicit"),
        "https://cdn.example/peer2.png",
        "single chat prefers non-empty user_profiles avatar_url over stale conversation row"
    );
    assert_eq!(
        find(&list, "2A_group"),
        "",
        "group conversation must not backfill from user profiles"
    );

    // Clearing peer-2 profile avatar falls back to conversation.avatar_url.
    profiles
        .inner
        .save_batch(&[UserProfile::new("peer-2").with_nickname("Peer Two")])
        .await
        .unwrap();
    let list_fallback = assembler.list(false).await.unwrap();
    assert_eq!(
        find(&list_fallback, "1A_explicit"),
        "https://cdn.example/explicit-conv.png",
        "single chat falls back to conversation.avatar_url when user_profiles avatar is empty"
    );

    // Update profile avatar -> subsequent read must reflect v2 (no stale v1).
    profiles
        .inner
        .save_batch(&[UserProfile::new("peer-1")
            .with_nickname("Peer One")
            .with_avatar("https://cdn.example/avatar-v2.png")])
        .await
        .unwrap();
    let updated = assembler.list(false).await.unwrap();
    assert_eq!(
        find(&updated, "1A_empty"),
        "https://cdn.example/avatar-v2.png",
        "profile update must immediately refresh backfilled avatar_url"
    );

    // Clear profile avatar -> must clear backfilled result rather than retaining stale URL.
    profiles
        .inner
        .save_batch(&[UserProfile::new("peer-1").with_nickname("Peer One")])
        .await
        .unwrap();
    let cleared = assembler.list(false).await.unwrap();
    assert_eq!(find(&cleared, "1A_empty"), "");
}
