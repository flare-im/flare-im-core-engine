use super::SqliteConversationRepo;
use flare_im_core_engine::ErrorCode;
use flare_im_core_engine::content::ContentBuilder;
use flare_im_core_engine::model::{Conversation, ConversationListQuery, MessagePreviewElem};
use flare_im_core_engine::storage::{ConversationReader, ConversationWriter};
use sqlx::{Row, SqlitePool};

async fn repo() -> SqliteConversationRepo {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    super::super::schema::init_schema(&pool).await.unwrap();
    SqliteConversationRepo::new(pool)
}

fn conversation(conversation_id: &str, conversation_seq: u64, text: &str) -> Conversation {
    Conversation {
        conversation_id: conversation_id.to_string(),
        business_type: "chat".to_string(),
        channel_id: conversation_id.to_string(),
        display_name: conversation_id.to_string(),
        last_message_id: Some(format!("msg-{conversation_seq}")),
        last_sender_id: Some("u1".to_string()),
        last_message_at: Some(conversation_seq * 1000),
        last_message_preview: Some(text.to_string()),
        last_message: Some(MessagePreviewElem {
            message_id: format!("msg-{conversation_seq}"),
            sender_id: "u1".to_string(),
            r#type: flare_im_core_engine::model::MessageType::Text,
            text: text.to_string(),
            time: conversation_seq * 1000,
        }),
        max_seq: conversation_seq,
        updated_at: conversation_seq * 1000,
        created_at: 1,
        ..Default::default()
    }
}

#[tokio::test]
async fn mention_only_survives_partial_summary_in_upgraded_database() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    super::super::schema::init_schema(&pool).await.unwrap();
    sqlx::query("ALTER TABLE conversations DROP COLUMN is_mention_only")
        .execute(&pool)
        .await
        .unwrap();
    super::super::schema::init_schema(&pool).await.unwrap();
    let repo = SqliteConversationRepo::new(pool);
    assert!(repo.list().await.unwrap().is_empty());

    let mut row = conversation("group", 1, "first");
    row.is_mention_only = Some(true);
    repo.save_one(&row).await.unwrap();
    let mut incoming = conversation("group", 2, "next");
    repo.save_one(&incoming).await.unwrap();
    assert_eq!(
        repo.get("group").await.unwrap().unwrap().is_mention_only,
        Some(true)
    );

    incoming.is_mention_only = Some(false);
    repo.save_one(&incoming).await.unwrap();
    assert_eq!(
        repo.get("group").await.unwrap().unwrap().is_mention_only,
        Some(false)
    );
}

#[tokio::test]
async fn opening_account_storage_restores_missing_conversations_from_local_messages() {
    let path = std::env::temp_dir().join(format!(
        "flare-conversation-repair-{}.db",
        uuid::Uuid::new_v4()
    ));
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let pool = SqlitePool::connect_with(options).await.unwrap();
    super::super::schema::init_schema(&pool).await.unwrap();
    let repo = SqliteConversationRepo::new(pool.clone());

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, sender_name, sender_display_name,
               encoded_content, text, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', ?, ?, ?)"#,
    )
    .bind("msg-orphan-1")
    .bind("conv-orphan")
    .bind("client-orphan-1")
    .bind("peer-1")
    .bind(1_i64)
    .bind(10_000_i64)
    .bind(10_000_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("peer-1")
    .bind("Peer One")
    .bind("Peer One")
    .bind("older")
    .bind(10_000_i64)
    .bind(10_000_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, sender_name, sender_display_name,
               encoded_content, text, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', ?, ?, ?)"#,
    )
    .bind("msg-orphan-2")
    .bind("conv-orphan")
    .bind("client-orphan-2")
    .bind("peer-1")
    .bind(2_i64)
    .bind(20_000_i64)
    .bind(20_000_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("peer-1")
    .bind("Peer One")
    .bind("Peer One")
    .bind("latest")
    .bind(20_000_i64)
    .bind(20_000_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    assert!(repo.get("conv-orphan").await.unwrap().is_none());
    assert!(
        repo.get_many(&["conv-orphan".into()])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(repo.list().await.unwrap().is_empty());
    assert!(
        repo.list_by_query(&ConversationListQuery::default())
            .await
            .unwrap()
            .is_empty()
    );
    drop(repo);
    pool.close().await;
    let url = super::super::super::provider::sqlite_database_url_from_path(&path);
    let stores = super::super::super::provider::open_sqlite_store_provider(&url, None)
        .await
        .unwrap();
    let listed = stores.conversations.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].conversation_id, "conv-orphan");
    assert_eq!(listed[0].channel_id, "peer-1");
    assert_eq!(
        listed[0].display_name, "",
        "a conversation rebuilt from messages has only ids, no name"
    );
    assert_eq!(listed[0].last_message_id.as_deref(), Some("msg-orphan-2"));
    assert_eq!(listed[0].last_sender_id.as_deref(), Some("peer-1"));
    assert_eq!(listed[0].last_message_at, Some(20_000));
    assert_eq!(listed[0].last_message_preview.as_deref(), Some("latest"));
    assert_eq!(listed[0].max_seq, 2);

    let loaded = stores
        .conversations
        .get("conv-orphan")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded.last_message_preview.as_deref(), Some("latest"));
    drop(stores);
    flare_im_core_engine_storage_sqlite::open_pool(&url)
        .await
        .unwrap()
        .close()
        .await;
    tokio::fs::remove_file(path).await.unwrap();
}

#[tokio::test]
async fn save_batch_keeps_local_latest_message_when_summary_is_stale() {
    let repo = repo().await;
    repo.save_one(&conversation("conv-1", 10, "new-local"))
        .await
        .unwrap();

    repo.save_one(&conversation("conv-1", 8, "old-server"))
        .await
        .unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.max_seq, 10);
    assert_eq!(loaded.last_message_preview.as_deref(), Some("new-local"));
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-10"));
}

#[tokio::test]
async fn save_batch_does_not_restore_messages_before_local_clear_floor() {
    let repo = repo().await;
    repo.save_one(&conversation("conv-1", 10, "before-delete"))
        .await
        .unwrap();
    repo.clear_local_chat_history("conv-1", 10).await.unwrap();

    repo.save_one(&conversation("conv-1", 10, "old-server"))
        .await
        .unwrap();
    let hidden = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(hidden.last_read_seq, 10);
    assert_eq!(hidden.unread_count, 0);
    assert!(hidden.last_message_id.is_none());
    assert!(hidden.last_message_preview.is_none());

    repo.save_one(&conversation("conv-1", 11, "after-readd"))
        .await
        .unwrap();
    let visible = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(visible.max_seq, 11);
    assert_eq!(visible.last_message_preview.as_deref(), Some("after-readd"));
    assert_eq!(visible.last_message_id.as_deref(), Some("msg-11"));
}

#[tokio::test]
async fn save_batch_does_not_treat_previous_sync_cursor_as_visible_floor() {
    let repo = repo().await;
    let mut polluted = conversation("conv-1", 10, "cursor-polluted");
    polluted.visible_after_seq = 10;
    repo.save_one(&polluted).await.unwrap();

    repo.save_one(&conversation("conv-1", 10, "server-summary"))
        .await
        .unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.visible_after_seq, 0);
    assert_eq!(
        loaded.last_message_preview.as_deref(),
        Some("server-summary")
    );
}

#[tokio::test]
async fn save_batch_keeps_local_remark_when_summary_has_none() {
    let repo = repo().await;
    let mut local = conversation("conv-1", 10, "hello");
    local.conversation_type = flare_im_core_engine::model::conversation::ConversationType::Single;
    local.channel_id = "peer-u2".to_string();
    local.account.remark = Some("我的备注".to_string());
    repo.save_one(&local).await.unwrap();

    let mut summary = conversation("conv-1", 10, "hello");
    summary.conversation_type = flare_im_core_engine::model::conversation::ConversationType::Single;
    summary.channel_id = "123456".to_string();
    summary.account.remark = None;
    repo.save_batch(&[summary]).await.unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.account.remark.as_deref(), Some("我的备注"));
    assert_eq!(loaded.channel_id, "peer-u2");
}

/// 名字列只存业务名：写入时等于自己 id 的名字一律存空串，真名字照存。
#[tokio::test]
async fn save_batch_never_stores_an_id_as_the_name() {
    let repo = repo().await;
    let mut by_channel = conversation("1A_peer", 1, "hi");
    by_channel.channel_id = "u_peer".to_string();
    by_channel.display_name = "u_peer".to_string();
    let mut by_id = conversation("2A_self", 1, "hi");
    by_id.channel_id = "g_1".to_string();
    by_id.display_name = " 2A_self ".to_string();
    let mut named = conversation("2A_named", 1, "hi");
    named.channel_id = "g_2".to_string();
    named.display_name = "0401".to_string();
    repo.save_batch(&[by_channel, by_id, named]).await.unwrap();
    assert_eq!(repo.get("1A_peer").await.unwrap().unwrap().display_name, "");
    assert_eq!(repo.get("2A_self").await.unwrap().unwrap().display_name, "");
    assert_eq!(
        repo.get("2A_named").await.unwrap().unwrap().display_name,
        "0401"
    );
}

/// 资料变化：返回对端是此人的单聊、最后一条由此人发出的会话、此人在成员预览里的无名群；
/// 只同步头像，名字列与旧的最后发送者名都不回写。
#[tokio::test]
async fn a_profile_change_reports_the_conversations_showing_the_person_and_writes_no_name() {
    use flare_im_core_engine::model::ConversationParticipant;
    use flare_im_core_engine::model::conversation::ConversationType;
    let repo = repo().await;
    let member = |id: &str| ConversationParticipant {
        user_id: id.to_string(),
        ..Default::default()
    };
    let mut single = conversation("1A_bob", 1, "hi");
    single.conversation_type = ConversationType::Single;
    single.channel_id = "u_bob".to_string();
    single.last_sender_id = Some("me".to_string());
    if let Some(last) = single.last_message.as_mut() {
        last.sender_id = "me".to_string();
    }
    let mut sent_by_bob = conversation("2A_named", 2, "hi");
    sent_by_bob.conversation_type = ConversationType::Group;
    sent_by_bob.channel_id = "g_named".to_string();
    sent_by_bob.display_name = "Design team".to_string();
    sent_by_bob.last_sender_id = Some("u_bob".to_string());
    sent_by_bob.last_sender_nickname = "Bob before".to_string();
    let mut unnamed = conversation("2A_unnamed", 3, "hi");
    unnamed.conversation_type = ConversationType::Group;
    unnamed.channel_id = "g_unnamed".to_string();
    unnamed.member_preview = vec![member("me"), member("u_bob")];
    let mut named_with_bob = conversation("2A_named_bob", 4, "hi");
    named_with_bob.conversation_type = ConversationType::Group;
    named_with_bob.channel_id = "g_nb".to_string();
    named_with_bob.display_name = "Ride".to_string();
    named_with_bob.member_preview = vec![member("me"), member("u_bob")];
    let mut unrelated = conversation("2A_other", 5, "hi");
    unrelated.conversation_type = ConversationType::Group;
    unrelated.channel_id = "g_other".to_string();
    unrelated.member_preview = vec![member("me"), member("u_bobby")];
    repo.save_batch(&[single, sent_by_bob, unnamed, named_with_bob, unrelated])
        .await
        .unwrap();

    let affected = repo
        .apply_user_profile_snapshot("u_bob", "Bob", "https://flare.test/bob.png")
        .await
        .unwrap();
    assert_eq!(affected, vec!["1A_bob", "2A_named", "2A_unnamed"]);
    let single = repo.get("1A_bob").await.unwrap().unwrap();
    assert_eq!(
        single.display_name, "",
        "the name column stays a business name"
    );
    assert_eq!(single.avatar_url, "https://flare.test/bob.png");
    let sent = repo.get("2A_named").await.unwrap().unwrap();
    assert_eq!(sent.last_sender_nickname, "Bob before");
    assert_eq!(sent.last_sender_avatar_url, "https://flare.test/bob.png");
}

#[tokio::test]
async fn member_nicknames_are_stored_apart_from_members_and_read_in_one_batch() {
    use flare_im_core_engine::storage::ParticipantDisplaySnapshot;
    let repo = repo().await;
    let changed = repo
        .save_member_nicknames(&[
            ParticipantDisplaySnapshot::new("2A_g", "u_a", "Group Ann"),
            ParticipantDisplaySnapshot::new("2A_g", "u_b", "u_b"),
            ParticipantDisplaySnapshot::new("2A_h", "u_a", "Other Ann"),
        ])
        .await
        .unwrap();
    assert_eq!(changed, vec!["2A_g", "2A_h"]);
    let again = repo
        .save_member_nicknames(&[ParticipantDisplaySnapshot::new("2A_g", "u_a", "Group Ann")])
        .await
        .unwrap();
    assert!(again.is_empty(), "an unchanged nickname changes nothing");
    let pairs = vec![
        ("2A_g".to_string(), "u_a".to_string()),
        ("2A_g".to_string(), "u_b".to_string()),
        ("2A_h".to_string(), "u_a".to_string()),
    ];
    let found = repo.member_nicknames(&pairs).await.unwrap();
    assert_eq!(
        found.len(),
        2,
        "a nickname equal to the user id is not stored"
    );
    assert_eq!(found.get(&pairs[0]).map(String::as_str), Some("Group Ann"));
    assert_eq!(found.get(&pairs[2]).map(String::as_str), Some("Other Ann"));

    let cleared = repo
        .save_member_nicknames(&[ParticipantDisplaySnapshot::new("2A_g", "u_a", "")])
        .await
        .unwrap();
    assert_eq!(cleared, vec!["2A_g"]);
    assert!(repo.member_nicknames(&pairs[..1]).await.unwrap().is_empty());
    repo.delete("2A_h").await.unwrap();
    assert!(repo.member_nicknames(&pairs[2..]).await.unwrap().is_empty());
}

#[tokio::test]
async fn save_batch_rejects_blank_conversation_id() {
    let repo = repo().await;
    let summary = conversation("   ", 1, "bad");

    let err = repo
        .save_batch(&[summary])
        .await
        .expect_err("blank conversation id must be rejected");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[tokio::test]
async fn list_prunes_legacy_blank_conversation_id_rows() {
    let repo = repo().await;
    sqlx::query(
        r#"INSERT INTO conversations (
               conversation_id, conversation_type, business_type, display_name,
               avatar_url, updated_at, created_at
           )
           VALUES ('', 1, 'single', 'bad', '', 0, 0)"#,
    )
    .execute(&repo.pool)
    .await
    .unwrap();

    let conversations = repo.list().await.unwrap();

    assert!(conversations.is_empty());
}

#[tokio::test]
async fn update_last_message_does_not_roll_back_newer_projection() {
    let repo = repo().await;
    repo.save_one(&conversation("conv-1", 10, "new-local"))
        .await
        .unwrap();

    repo.update_last_message("conv-1", "msg-8", "u2", 8000, Some("old-server"), 8)
        .await
        .unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.max_seq, 10);
    assert_eq!(loaded.last_message_preview.as_deref(), Some("new-local"));
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-10"));
}

#[tokio::test]
async fn update_last_message_accepts_newer_time_when_summary_max_seq_is_ahead() {
    let repo = repo().await;
    let mut summary = conversation("conv-1", 99, "stale-summary");
    summary.last_message_id = Some("msg-11".to_string());
    summary.last_sender_id = Some("u1".to_string());
    summary.last_message_at = Some(11_000);
    summary.last_message_preview = Some("stale-summary".to_string());
    repo.save_one(&summary).await.unwrap();

    repo.update_last_message("conv-1", "msg-12", "u2", 12_345, Some("111"), 12)
        .await
        .unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.max_seq, 99);
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-12"));
    assert_eq!(loaded.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(loaded.last_message_at, Some(12_345));
    assert_eq!(loaded.last_message_preview.as_deref(), Some("111"));
}

#[tokio::test]
async fn save_batch_does_not_erase_local_preview_with_empty_newer_summary() {
    let repo = repo().await;
    repo.save_one(&conversation("conv-1", 10, "local-preview"))
        .await
        .unwrap();

    let mut summary = conversation("conv-1", 11, "");
    summary.last_message_id = Some("msg-11".to_string());
    summary.last_sender_id = Some("u2".to_string());
    summary.last_message_at = Some(11_000);
    summary.last_message_preview = None;
    summary.last_message = None;
    repo.save_one(&summary).await.unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.max_seq, 11);
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-10"));
    assert_eq!(loaded.last_sender_id.as_deref(), Some("u1"));
    assert_eq!(loaded.last_message_at, Some(10_000));
    assert_eq!(
        loaded.last_message_preview.as_deref(),
        Some("local-preview")
    );
}

/// member_preview 必须落库、且不被后续不带它的局部更新抹掉。
///
/// 单聊的 channel_id / display_name 在服务端恒为空（同一行被会话两端共用，
/// 装不下各自的对端），member_preview 是端上认出「对端是谁」的唯一通道。
///
/// 这条判据同时守两个坑，两个都会静默失效：
/// 1. 不落库 → 冷启内存里有、标题正确，但任何一次从库重读就退化成「会话」；
/// 2. 落了库但读旧值的 SELECT 忘记带上这一列 → 沿用逻辑永远读到 None，
///    于是第一条不带 preview 的局部更新就把它清空。实测就是栽在第 2 点上。
#[tokio::test]
async fn save_batch_persists_member_preview_and_keeps_it_on_partial_update() {
    let repo = repo().await;

    let mut first = conversation("conv-1", 10, "hello");
    first.participant_version = 2;
    first.member_preview = vec![
        flare_im_core_engine::model::ConversationParticipant {
            user_id: "me".to_string(),
            ..Default::default()
        },
        flare_im_core_engine::model::ConversationParticipant {
            user_id: "peer".to_string(),
            ..Default::default()
        },
    ];
    repo.save_one(&first).await.unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(
        loaded.member_preview.len(),
        2,
        "member_preview 没有落库，端上刷新一次就认不出对端了"
    );

    // 局部更新（未读/新消息等）不带 member_preview——绝不能把它清空
    let partial = conversation("conv-1", 11, "world");
    assert!(partial.member_preview.is_empty());
    repo.save_one(&partial).await.unwrap();

    let after = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(after.participant_version, 2);
    assert_eq!(after.max_seq, 11, "局部更新本身应当生效");
    assert_eq!(
        after
            .member_preview
            .iter()
            .map(|p| p.user_id.as_str())
            .collect::<Vec<_>>(),
        vec!["me", "peer"],
        "不带 member_preview 的局部更新把已有成员预览抹掉了"
    );
}

#[tokio::test]
async fn list_by_query_filters_unread_type_keyword_and_marked_messages() {
    let repo = repo().await;
    let mut single = conversation("conv-single", 10, "needle marked");
    single.conversation_type = flare_im_core_engine::model::conversation::ConversationType::Single;
    single.unread_count = 2;
    repo.save_one(&single).await.unwrap();

    let mut group = conversation("conv-group", 8, "needle plain");
    group.conversation_type = flare_im_core_engine::model::conversation::ConversationType::Group;
    group.unread_count = 1;
    repo.save_one(&group).await.unwrap();

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, encoded_content, text, attributes, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', ?, ?, ?, ?)"#,
    )
    .bind("marked-msg")
    .bind("conv-single")
    .bind("client-marked-msg")
    .bind("u2")
    .bind(10_i64)
    .bind(10_000_i64)
    .bind(10_000_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("u2")
    .bind("needle marked")
    .bind(r#"{"markType":"1"}"#)
    .bind(10_000_i64)
    .bind(10_000_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    let filtered = repo
        .list_by_query(&ConversationListQuery {
            keyword: Some("needle".to_string()),
            unread_only: true,
            has_marked_messages: true,
            conversation_types: vec![
                flare_im_core_engine::model::conversation::ConversationType::Single,
            ],
            ..ConversationListQuery::default()
        })
        .await
        .unwrap();

    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].conversation_id, "conv-single");
}

#[tokio::test]
async fn update_unread_to_zero_clears_mention_badge() {
    let repo = repo().await;
    let mut conversation = conversation("conv-mention", 10, "mention");
    conversation.unread_count = 2;
    conversation.mention_count = 1;
    conversation.mention_me = true;
    repo.save_one(&conversation).await.unwrap();

    repo.update_unread("conv-mention", 0, 10).await.unwrap();

    let loaded = repo.get("conv-mention").await.unwrap().unwrap();
    assert_eq!(loaded.unread_count, 0);
    assert_eq!(loaded.mention_count, 0);
    assert!(!loaded.mention_me);

    let filtered = repo
        .list_by_query(&ConversationListQuery {
            mention_me_only: true,
            ..ConversationListQuery::default()
        })
        .await
        .unwrap();
    assert!(filtered.is_empty());
}

#[tokio::test]
async fn read_model_uses_latest_visible_message_when_summary_preview_is_missing() {
    let repo = repo().await;
    let mut summary = conversation("conv-1", 12, "");
    summary.last_message_id = None;
    summary.last_sender_id = None;
    summary.last_message_at = Some(12_000);
    summary.last_message_preview = None;
    summary.last_message = None;
    summary.visible_after_seq = 10;
    repo.save_one(&summary).await.unwrap();

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, encoded_content, text, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', ?, ?, ?)"#,
    )
    .bind("msg-12")
    .bind("conv-1")
    .bind("client-12")
    .bind("u2")
    .bind(12_i64)
    .bind(12_345_i64)
    .bind(12_300_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("u2")
    .bind("latest-visible")
    .bind(12_345_i64)
    .bind(12_345_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-12"));
    assert_eq!(loaded.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(loaded.last_message_at, Some(12_345));
    assert_eq!(
        loaded.last_message_preview.as_deref(),
        Some("latest-visible")
    );

    let listed = repo.list().await.unwrap();
    assert_eq!(
        listed[0].last_message_preview.as_deref(),
        Some("latest-visible")
    );
}

#[tokio::test]
async fn read_model_uses_latest_visible_message_when_summary_preview_is_stale() {
    let repo = repo().await;
    let mut summary = conversation("conv-1", 12, "stale-summary");
    summary.account.remark = Some("local title".to_string());
    summary.last_message_id = Some("msg-11".to_string());
    summary.last_sender_id = Some("u1".to_string());
    summary.last_message_at = Some(11_000);
    summary.max_seq = 12;
    repo.save_one(&summary).await.unwrap();

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, encoded_content, text, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', ?, ?, ?)"#,
    )
    .bind("msg-12")
    .bind("conv-1")
    .bind("client-12")
    .bind("u2")
    .bind(12_i64)
    .bind(12_345_i64)
    .bind(12_300_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("u2")
    .bind("latest-visible")
    .bind(12_345_i64)
    .bind(12_345_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    let ids = ["conv-1".to_string(), "missing".to_string()];
    let snapshots = repo.get_stored_many(&ids).await.unwrap();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].account.remark.as_deref(), Some("local title"));
    assert_eq!(
        snapshots[0].last_message_preview.as_deref(),
        Some("stale-summary")
    );

    let hydrated = repo.get_many(&ids).await.unwrap();
    assert_eq!(hydrated.len(), 1);
    assert_eq!(
        hydrated[0].last_message_preview.as_deref(),
        Some("latest-visible")
    );
    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-12"));
    assert_eq!(loaded.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(loaded.last_message_at, Some(12_345));
    assert_eq!(
        loaded.last_message_preview.as_deref(),
        Some("latest-visible")
    );
}

#[tokio::test]
async fn read_model_uses_newer_local_message_when_summary_max_seq_is_ahead() {
    let repo = repo().await;
    let mut summary = conversation("conv-1", 99, "stale-summary");
    summary.last_message_id = Some("msg-11".to_string());
    summary.last_sender_id = Some("u1".to_string());
    summary.last_message_at = Some(11_000);
    summary.last_message_preview = Some("stale-summary".to_string());
    summary.max_seq = 99;
    repo.save_one(&summary).await.unwrap();

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, encoded_content, text, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', ?, ?, ?)"#,
    )
    .bind("msg-12")
    .bind("conv-1")
    .bind("client-12")
    .bind("u2")
    .bind(12_i64)
    .bind(12_345_i64)
    .bind(12_300_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("u2")
    .bind("111")
    .bind(12_345_i64)
    .bind(12_345_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.max_seq, 99);
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-12"));
    assert_eq!(loaded.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(loaded.last_message_at, Some(12_345));
    assert_eq!(loaded.last_message_preview.as_deref(), Some("111"));
}

#[tokio::test]
async fn read_model_uses_extra_content_text_when_message_text_is_missing() {
    let repo = repo().await;
    let mut summary = conversation("conv-1", 99, "stale-summary");
    summary.last_message_id = Some("msg-11".to_string());
    summary.last_sender_id = Some("u1".to_string());
    summary.last_message_at = Some(11_000);
    summary.last_message_preview = Some("stale-summary".to_string());
    summary.max_seq = 99;
    repo.save_one(&summary).await.unwrap();

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, encoded_content, text, attributes, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', NULL, ?, ?, ?)"#,
    )
    .bind("msg-12")
    .bind("conv-1")
    .bind("client-12")
    .bind("u2")
    .bind(12_i64)
    .bind(12_345_i64)
    .bind(12_300_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("u2")
    .bind(r#"{"contentText":"111"}"#)
    .bind(12_345_i64)
    .bind(12_345_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    assert_eq!(loaded.max_seq, 99);
    assert_eq!(loaded.last_message_id.as_deref(), Some("msg-12"));
    assert_eq!(loaded.last_sender_id.as_deref(), Some("u2"));
    assert_eq!(loaded.last_message_at, Some(12_345));
    assert_eq!(loaded.last_message_preview.as_deref(), Some("111"));
}

#[tokio::test]
async fn account_repair_restores_message_preview_from_encoded_content() {
    let repo = repo().await;
    let mut summary = conversation("conv-1", 31, "");
    summary.last_message_id = Some("msg-31".to_string());
    summary.last_sender_id = Some("u2".to_string());
    summary.last_message_at = Some(31_000);
    summary.last_message_preview = None;
    summary.last_message = None;
    summary.unread_count = 31;
    repo.save_one(&summary).await.unwrap();

    let encoded = ContentBuilder::text("encoded-body").build().encode();
    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, encoded_content, text, attributes, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, '{}', ?, ?)"#,
    )
    .bind("msg-31")
    .bind("conv-1")
    .bind("client-31")
    .bind("u2")
    .bind(31_i64)
    .bind(31_000_i64)
    .bind(31_000_i64)
    .bind(1_i32)
    .bind(1_i32)
    .bind("u2")
    .bind(encoded)
    .bind(31_000_i64)
    .bind(31_000_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    repo.repair_account_projections().await.unwrap();
    let loaded = repo.get("conv-1").await.unwrap().unwrap();
    let preview = loaded.last_message_preview.as_deref().unwrap_or_default();
    assert!(preview.contains("im.preview.user_text"));
    assert!(preview.contains("encoded-body"));

    let row = sqlx::query("SELECT text FROM messages WHERE server_id = 'msg-31'")
        .fetch_one(&repo.pool)
        .await
        .unwrap();
    let repaired_text: Option<String> = row.try_get("text").unwrap();
    assert_eq!(
        repaired_text.as_deref(),
        loaded.last_message_preview.as_deref()
    );
}

#[tokio::test]
async fn account_repair_merges_single_chat_channel_alias_messages() {
    let repo = repo().await;
    let mut canonical = conversation("cid-canonical", 17, "");
    canonical.conversation_type =
        flare_im_core_engine::model::conversation::ConversationType::Single;
    canonical.channel_id = "peer-12".to_string();
    canonical.display_name = "peer-12".to_string();
    canonical.last_message_id = None;
    canonical.last_sender_id = None;
    canonical.last_message_at = None;
    canonical.last_message_preview = None;
    canonical.last_message = None;
    canonical.unread_count = 17;
    repo.save_one(&canonical).await.unwrap();

    sqlx::query(
        r#"INSERT INTO messages (
               server_id, conversation_id, client_msg_id, sender_id, conversation_seq,
               created_at, client_created_at, conversation_type, message_type,
               channel_id, sender_name, sender_display_name,
               encoded_content, text, sort_ts, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, X'', ?, ?, ?)"#,
    )
    .bind("server-alias-latest")
    .bind("peer-12")
    .bind("client-alias-latest")
    .bind("peer-12")
    .bind(17_i64)
    .bind(17_000_i64)
    .bind(17_000_i64)
    .bind(flare_im_core_engine::model::conversation::ConversationType::Single.to_proto_int())
    .bind(1_i32)
    .bind("peer-12")
    .bind("Peer 12")
    .bind("Peer 12")
    .bind("hello-from-peer")
    .bind(17_000_i64)
    .bind(17_000_i64)
    .execute(&repo.pool)
    .await
    .unwrap();

    repo.repair_account_projections().await.unwrap();
    let loaded = repo.get("cid-canonical").await.unwrap().unwrap();
    assert_eq!(loaded.unread_count, 17);
    assert_eq!(
        loaded.last_message_preview.as_deref(),
        Some("hello-from-peer")
    );
    assert_eq!(
        loaded.last_message_id.as_deref(),
        Some("server-alias-latest")
    );

    let message_conversation_id: String =
        sqlx::query_scalar("SELECT conversation_id FROM messages WHERE server_id = ?")
            .bind("server-alias-latest")
            .fetch_one(&repo.pool)
            .await
            .unwrap();
    assert_eq!(message_conversation_id, "cid-canonical");
}
#[tokio::test]
async fn sqlite_and_memory_share_summary_merge_under_reordered_updates() {
    use flare_im_core_engine::model::{EXT_SETTINGS_DIRTY, EXT_USER_SETTINGS_VERSION};
    use flare_im_core_engine::storage::in_memory_im_provider;
    let sql = repo().await;
    let memory = in_memory_im_provider().conversations;
    let mut local = conversation("chat", 20, "latest");
    local.last_read_seq = 12;
    local.unread_count = 4;
    local.mention_count = 2;
    local.mention_me = true;
    local.account.remark = Some("local remark".into());
    local.is_pinned = true;
    local.draft = Some("offline draft".into());
    local.ext.insert(EXT_SETTINGS_DIRTY.into(), "1".into());
    local
        .ext
        .insert(EXT_USER_SETTINGS_VERSION.into(), "5".into());
    flare_im_core_engine::storage::set_local_cleared_through_seq(&mut local.ext, 10);
    let mut stale = conversation("chat", 15, "older");
    stale.last_read_seq = 11;
    let mut newer = conversation("chat", 24, "newer");
    newer.last_read_seq = 18;
    newer.unread_count = 3;
    newer
        .ext
        .insert(EXT_USER_SETTINGS_VERSION.into(), "6".into());
    for incoming in [local, stale.clone(), newer, stale] {
        sql.save_one(&incoming).await.unwrap();
        memory.save_one(&incoming).await.unwrap();
        let a = sql.get("chat").await.unwrap().unwrap();
        let b = memory.get("chat").await.unwrap().unwrap();
        assert_eq!(
            (
                a.max_seq,
                a.last_read_seq,
                a.unread_count,
                a.mention_count,
                a.mention_me
            ),
            (
                b.max_seq,
                b.last_read_seq,
                b.unread_count,
                b.mention_count,
                b.mention_me
            )
        );
        assert_eq!(
            (
                &a.ext,
                &a.account.remark,
                &a.draft,
                a.is_pinned,
                a.visible_after_seq,
                &a.last_message_id,
                &a.last_message_preview
            ),
            (
                &b.ext,
                &b.account.remark,
                &b.draft,
                b.is_pinned,
                b.visible_after_seq,
                &b.last_message_id,
                &b.last_message_preview
            )
        );
    }
    let final_row = sql.get("chat").await.unwrap().unwrap();
    assert_eq!(
        (
            final_row.max_seq,
            final_row.last_read_seq,
            final_row.unread_count
        ),
        (24, 18, 3)
    );
    assert_eq!(final_row.last_message_id.as_deref(), Some("msg-24"));
    assert_eq!(final_row.account.remark.as_deref(), Some("local remark"));
}
