use super::super::super::super::sqlite;
use super::*;

#[tokio::test]
async fn apply_edit_event_ignores_stale_seq_and_accepts_newer_seq() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-1".to_string(),
        client_msg_id: "client-1".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        encoded_content: b"old".to_vec(),
        ..Default::default()
    };
    repo.save_batch(std::slice::from_ref(&message))
        .await
        .unwrap();

    // 首次编辑（seq=100）应用。
    let first = repo
        .apply_edit_event("server-1", b"first".to_vec(), Some(100))
        .await
        .unwrap();
    assert_eq!(first, EditApplyResult::Applied);
    assert_eq!(
        repo.get("server-1").await.unwrap().unwrap().encoded_content,
        b"first".to_vec()
    );

    // 陈旧/重复（seq<=100）忽略，内容不变。
    let stale = repo
        .apply_edit_event("server-1", b"stale".to_vec(), Some(100))
        .await
        .unwrap();
    assert_eq!(stale, EditApplyResult::IgnoredStale);
    assert_eq!(
        repo.get("server-1").await.unwrap().unwrap().encoded_content,
        b"first".to_vec()
    );

    // 关键回归：更高 seq 的第二次编辑必须应用（修复前因 edit_version 恒为 1 被误判陈旧丢弃）。
    let newer = repo
        .apply_edit_event("server-1", b"second".to_vec(), Some(150))
        .await
        .unwrap();
    assert_eq!(newer, EditApplyResult::Applied);
    let after_new = repo.get("server-1").await.unwrap().unwrap();
    assert_eq!(after_new.encoded_content, b"second".to_vec());
    assert_eq!(
        after_new
            .attributes
            .get("messageFsmState")
            .map(String::as_str),
        Some("EDITED")
    );
}

#[tokio::test]
async fn apply_pin_event_ignores_stale_seq_and_accepts_newer_seq() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-2".to_string(),
        client_msg_id: "client-2".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(&[message]).await.unwrap();

    let applied = repo
        .apply_pin_event("server-2", true, Some(10))
        .await
        .unwrap();
    assert_eq!(applied, OperationApplyResult::Applied);

    let stale = repo
        .apply_pin_event("server-2", false, Some(9))
        .await
        .unwrap();
    assert_eq!(stale, OperationApplyResult::IgnoredStale);

    let after_stale = repo.get("server-2").await.unwrap().unwrap();
    assert_eq!(
        after_stale.attributes.get("pinned").map(String::as_str),
        Some("true")
    );

    let newer = repo
        .apply_pin_event("server-2", false, Some(11))
        .await
        .unwrap();
    assert_eq!(newer, OperationApplyResult::Applied);
    let after_new = repo.get("server-2").await.unwrap().unwrap();
    assert_eq!(
        after_new.attributes.get("pinned").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        after_new
            .attributes
            .get("lastPinEventSeq")
            .map(String::as_str),
        Some("11")
    );
}

#[tokio::test]
async fn save_batch_preserves_pin_event_attributes_when_snapshot_omits_them() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-2-persist".to_string(),
        client_msg_id: "client-2-persist".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(std::slice::from_ref(&message))
        .await
        .unwrap();

    let applied = repo
        .apply_pin_event("server-2-persist", true, Some(10))
        .await
        .unwrap();
    assert_eq!(applied, OperationApplyResult::Applied);

    let mut snapshot = message.clone();
    snapshot.attributes.clear();
    snapshot.updated_at = 20;
    repo.save_batch(&[snapshot]).await.unwrap();

    let after_snapshot = repo.get("server-2-persist").await.unwrap().unwrap();
    assert_eq!(
        after_snapshot.attributes.get("pinned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        after_snapshot
            .attributes
            .get("lastPinEventSeq")
            .map(String::as_str),
        Some("10")
    );

    let unapplied = repo
        .apply_pin_event("server-2-persist", false, Some(11))
        .await
        .unwrap();
    assert_eq!(unapplied, OperationApplyResult::Applied);

    let mut second_snapshot = message;
    second_snapshot.attributes.clear();
    second_snapshot.updated_at = 30;
    repo.save_batch(&[second_snapshot]).await.unwrap();

    let after_unpin_snapshot = repo.get("server-2-persist").await.unwrap().unwrap();
    assert_eq!(
        after_unpin_snapshot
            .attributes
            .get("pinned")
            .map(String::as_str),
        Some("false")
    );
    assert_eq!(
        after_unpin_snapshot
            .attributes
            .get("lastPinEventSeq")
            .map(String::as_str),
        Some("11")
    );
}

#[tokio::test]
async fn apply_mark_event_ignores_stale_seq_and_accepts_newer_seq() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-3".to_string(),
        client_msg_id: "client-3".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(&[message]).await.unwrap();

    let applied = repo
        .apply_mark_event("server-3", 7, Some("#ff0000"), true, Some(20))
        .await
        .unwrap();
    assert_eq!(applied, OperationApplyResult::Applied);

    let stale = repo
        .apply_mark_event("server-3", 7, None, false, Some(19))
        .await
        .unwrap();
    assert_eq!(stale, OperationApplyResult::IgnoredStale);

    let after_stale = repo.get("server-3").await.unwrap().unwrap();
    assert_eq!(
        after_stale.attributes.get("markType").map(String::as_str),
        Some("7")
    );
    assert_eq!(
        after_stale.attributes.get("markColor").map(String::as_str),
        Some("#ff0000")
    );

    let newer = repo
        .apply_mark_event("server-3", 7, None, false, Some(21))
        .await
        .unwrap();
    assert_eq!(newer, OperationApplyResult::Applied);

    let after_new = repo.get("server-3").await.unwrap().unwrap();
    assert!(!after_new.attributes.contains_key("markType"));
    assert!(!after_new.attributes.contains_key("markColor"));
    assert_eq!(
        after_new
            .attributes
            .get("lastMarkEventSeq")
            .map(String::as_str),
        Some("21")
    );
}

#[tokio::test]
async fn apply_reaction_event_ignores_stale_seq_and_accepts_newer_seq() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-4".to_string(),
        client_msg_id: "client-4".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(&[message]).await.unwrap();

    let applied = repo
        .apply_reaction_event(
            "conv-1",
            "server-4",
            "u2",
            "👍",
            ReactionAction::Add as i32,
            Some(30),
        )
        .await
        .unwrap();
    assert_eq!(applied, OperationApplyResult::Applied);

    let stale = repo
        .apply_reaction_event(
            "conv-1",
            "server-4",
            "u2",
            "👍",
            ReactionAction::Remove as i32,
            Some(29),
        )
        .await
        .unwrap();
    assert_eq!(stale, OperationApplyResult::IgnoredStale);

    let reactions = repo
        .list_reactions(&["server-4".to_string()])
        .await
        .unwrap();
    assert_eq!(
        reactions
            .get("server-4")
            .and_then(|entries| entries.iter().find(|entry| entry.emoji == "👍"))
            .map(|entry| entry.count),
        Some(1)
    );

    let newer = repo
        .apply_reaction_event(
            "conv-1",
            "server-4",
            "u2",
            "👍",
            ReactionAction::Remove as i32,
            Some(31),
        )
        .await
        .unwrap();
    assert_eq!(newer, OperationApplyResult::Applied);

    let reactions_after_remove = repo
        .list_reactions(&["server-4".to_string()])
        .await
        .unwrap();
    assert!(!reactions_after_remove.contains_key("server-4"));
}

#[tokio::test]
async fn rejected_reaction_write_does_not_advance_its_clock() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "atomic-reaction".into(),
        conversation_id: "c".into(),
        ..Default::default()
    };
    repo.save_one(&message).await.unwrap();
    sqlx::query("CREATE TRIGGER reject_reaction BEFORE INSERT ON message_reactions BEGIN SELECT RAISE(ABORT, 'injected write failure'); END").execute(&repo.pool).await.unwrap();
    assert!(
        repo.apply_reaction_event(
            "c",
            "atomic-reaction",
            "u",
            "👍",
            ReactionAction::Add as i32,
            Some(10)
        )
        .await
        .is_err()
    );
    sqlx::query("DROP TRIGGER reject_reaction")
        .execute(&repo.pool)
        .await
        .unwrap();
    assert_eq!(
        repo.apply_reaction_event(
            "c",
            "atomic-reaction",
            "u",
            "👍",
            ReactionAction::Add as i32,
            Some(10)
        )
        .await
        .unwrap(),
        OperationApplyResult::Applied
    );
    assert_eq!(
        repo.list_reactions(&["atomic-reaction".into()])
            .await
            .unwrap()["atomic-reaction"][0]
            .user_ids,
        vec!["u"]
    );
}

#[tokio::test]
async fn apply_reaction_remove_clears_message_snapshot_immediately() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-local-reaction".to_string(),
        client_msg_id: "client-local-reaction".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(&[message]).await.unwrap();

    repo.apply_reaction(
        "conv-1",
        "server-local-reaction",
        "u1",
        "👍",
        ReactionAction::Add as i32,
    )
    .await
    .unwrap();
    let added = repo.get("server-local-reaction").await.unwrap().unwrap();
    assert_eq!(added.reactions.len(), 1);

    repo.apply_reaction(
        "conv-1",
        "server-local-reaction",
        "u1",
        "👍",
        ReactionAction::Remove as i32,
    )
    .await
    .unwrap();
    let removed = repo.get("server-local-reaction").await.unwrap().unwrap();
    assert!(removed.reactions.is_empty());
    assert_eq!(removed.attributes["reactionsJson"], "[]");
}

#[tokio::test]
async fn save_batch_without_reaction_snapshot_keeps_existing_reactions() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-5".to_string(),
        client_msg_id: "client-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(&[message]).await.unwrap();

    repo.apply_reaction_event(
        "conv-1",
        "server-5",
        "u2",
        "👍",
        ReactionAction::Add as i32,
        Some(1),
    )
    .await
    .unwrap();
    let before = repo
        .list_reactions(&["server-5".to_string()])
        .await
        .unwrap();
    assert_eq!(
        before
            .get("server-5")
            .and_then(|entries| entries.iter().find(|entry| entry.emoji == "👍"))
            .map(|entry| entry.count),
        Some(1)
    );

    // 模拟同步下行：消息不带 reactions 快照（attributes 无 reactionsJson、reactions 为空）。
    let sync_message = IMMessage {
        server_id: "server-5".to_string(),
        client_msg_id: "client-5".to_string(),
        conversation_id: "conv-1".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(&[sync_message]).await.unwrap();

    let after = repo
        .list_reactions(&["server-5".to_string()])
        .await
        .unwrap();
    assert_eq!(
        after
            .get("server-5")
            .and_then(|entries| entries.iter().find(|entry| entry.emoji == "👍"))
            .map(|entry| entry.count),
        Some(1)
    );
}

#[tokio::test]
async fn apply_reaction_event_before_message_arrival_is_not_lost() {
    let repo = make_repo().await;

    // 先收到 reaction 事件（消息主体尚未落库）
    let applied = repo
        .apply_reaction_event(
            "conv-9",
            "server-9",
            "u9",
            "👍",
            ReactionAction::Add as i32,
            Some(9),
        )
        .await
        .unwrap();
    assert_eq!(applied, OperationApplyResult::Applied);

    let before = repo
        .list_reactions(&["server-9".to_string()])
        .await
        .unwrap();
    assert_eq!(
        before
            .get("server-9")
            .and_then(|entries| entries.iter().find(|entry| entry.emoji == "👍"))
            .map(|entry| entry.count),
        Some(1)
    );

    // 后续消息同步到本地
    let message = IMMessage {
        server_id: "server-9".to_string(),
        client_msg_id: "client-9".to_string(),
        conversation_id: "conv-9".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    repo.save_batch(&[message]).await.unwrap();

    // 反应仍可通过消息 ID 聚合读取，确保 UI 可展示
    let after = repo
        .list_reactions(&["server-9".to_string()])
        .await
        .unwrap();
    assert_eq!(
        after
            .get("server-9")
            .and_then(|entries| entries.iter().find(|entry| entry.emoji == "👍"))
            .map(|entry| entry.count),
        Some(1)
    );
}

/// 身份缓存读路径:命中缓存→当前身份;miss→消息内嵌发送时快照;都无→结构化的「无名」,不回退 sender_id。
/// 印证"写时/同步时把身份喂进缓存,读时直接批量 join,无需逐条组装"的设计。
#[tokio::test]
async fn timeline_read_resolves_current_identity_then_falls_back() {
    use flare_im_core_engine::prelude::{IMClient, SdkConfigOverlay};
    use flare_im_core_engine::spi::{DisplayName, NameEntity, NameSource};
    use flare_im_core_engine::storage::UserProfile;

    let root = std::env::temp_dir().join(format!("flare-sender-profile-{}", uuid::Uuid::new_v4()));
    let client = IMClient::new();
    client
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let (db, observed) = observed_store::ObservedStore::wrap(sqlite());
    client.prepare("viewer", db).await.unwrap();
    let stores = observed.opened();
    let m1 = text_message("s1", "conv", "u1", 1, 1_000, "from u1"); // 将命中缓存
    let mut m2 = text_message("s2", "conv", "u2", 2, 2_000, "from u2");
    m2.sender_name = "Bob".to_string(); // 无缓存,但消息内嵌快照
    let m3 = text_message("s3", "conv", "u3", 3, 3_000, "from u3"); // 无缓存且无快照
    stores.messages.save_batch(&[m1, m2, m3]).await.unwrap();

    // 业务端 upsert 等价:把当前身份写进缓存
    stores
        .save_user_profiles(&[UserProfile {
            user_id: "u1".into(),
            nickname: "Alice".into(),
            avatar_url: String::new(),
            alias: String::new(),
        }])
        .await
        .unwrap();

    let list = client
        .connected_apis()
        .await
        .unwrap()
        .message_api
        .list("conv", 0, 50)
        .await
        .unwrap()
        .value;
    let name_of = |id: &str| {
        list.iter()
            .find(|m| m.server_id == id)
            .unwrap()
            .sender
            .clone()
    };
    assert_eq!(
        name_of("s1"),
        DisplayName::named("Alice", NameSource::Profile),
        "缓存命中→当前身份"
    );
    assert_eq!(
        name_of("s2"),
        DisplayName::named("Bob", NameSource::Snapshot),
        "缓存 miss→内嵌发送时快照"
    );
    assert_eq!(
        name_of("s3"),
        DisplayName::unnamed(NameEntity::Person, "u3"),
        "都无→无名,不把 sender_id 当名字"
    );
    client.uninit().await.unwrap();
    drop(stores);
    std::fs::remove_dir_all(root).unwrap();
}

/// The sender's timeline draws its upload bar from `local_state.uploading` / `upload_progress`. SQLite used to keep
/// only sending/failed/is_local and read the other two back as false/0, so native clients never showed any progress.
#[tokio::test]
async fn upload_progress_survives_a_round_trip_through_both_writers() {
    let repo = make_repo().await;

    let mut single = text_message(
        "client-upload-single",
        "conv-upload",
        "u1",
        0,
        1_000,
        "file",
    );
    single.client_msg_id = "client-upload-single".to_string();
    single.local_state.sending = true;
    single.local_state.is_local = true;
    single.local_state.uploading = true;
    single.local_state.upload_progress = 37;
    repo.save_one(&single).await.unwrap();

    let mut batch = text_message(
        "client-upload-batch",
        "conv-upload",
        "u1",
        0,
        2_000,
        "album",
    );
    batch.client_msg_id = "client-upload-batch".to_string();
    batch.local_state.sending = true;
    batch.local_state.is_local = true;
    batch.local_state.uploading = true;
    batch.local_state.upload_progress = 250;
    repo.save_batch(&[batch]).await.unwrap();

    let single = repo
        .get_by_client_msg_id("client-upload-single")
        .await
        .unwrap()
        .expect("single");
    assert!(single.local_state.uploading);
    assert_eq!(single.local_state.upload_progress, 37);
    let batch = repo
        .get_by_client_msg_id("client-upload-batch")
        .await
        .unwrap()
        .expect("batch");
    assert!(batch.local_state.uploading);
    assert_eq!(
        batch.local_state.upload_progress, 100,
        "stored progress is capped at 100"
    );
}

/// A database created before the upload columns existed gains them on open, and its rows read as not uploading.
#[tokio::test]
async fn an_older_database_gains_the_upload_columns() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let repo = SqliteMessageRepo::new(pool.clone());
    let mut old = text_message("s-old", "conv-old", "u1", 1, 1_000, "before");
    old.client_msg_id = "client-old".to_string();
    repo.save_one(&old).await.unwrap();
    sqlx::query("ALTER TABLE messages DROP COLUMN uploading")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE messages DROP COLUMN upload_progress")
        .execute(&pool)
        .await
        .unwrap();

    sqlite_init_schema(&pool).await.unwrap();

    let stored = repo
        .get_by_client_msg_id("client-old")
        .await
        .unwrap()
        .expect("old row");
    assert!(!stored.local_state.uploading);
    assert_eq!(stored.local_state.upload_progress, 0);
}

fn plugin_state(
    version: u64,
    status: &str,
) -> flare_im_plugin_sdk_protocol::ui::PluginMessageState {
    serde_json::from_value(serde_json::json!({"version": version, "values": {"status": status}}))
        .unwrap()
}

fn plugin_status(message: &IMMessage) -> Option<(u64, String)> {
    let state = message.plugin_message_state()?;
    Some((state.version, state.values["status"].as_str()?.to_string()))
}

#[tokio::test]
async fn plugin_message_state_is_monotonic_and_survives_ack_sync_and_edit() {
    let repo = make_repo().await;
    let mut pending = text_message("client-plugin-1", "conv-plugin", "u1", 0, 1_000, "card");
    pending.client_msg_id = "client-plugin-1".to_string();
    pending.status = MessageStatus::Created;
    pending.local_state.sending = true;
    pending.local_state.is_local = true;
    repo.save_batch(std::slice::from_ref(&pending))
        .await
        .unwrap();

    assert_eq!(
        repo.apply_plugin_message_state("missing", &plugin_state(1, "open"))
            .await
            .unwrap(),
        OperationApplyResult::NotFound
    );
    assert_eq!(
        repo.apply_plugin_message_state("client-plugin-1", &plugin_state(2, "open"))
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );

    // The ACK replaces the optimistic row and does not carry the keys itself.
    let mut acked = pending;
    acked.server_id = "server-plugin-1".to_string();
    acked.conversation_seq = 5;
    acked.status = MessageStatus::Persisted;
    acked.attributes.clear();
    repo.update_after_ack("client-plugin-1", &acked)
        .await
        .unwrap();
    let stored = repo.get("server-plugin-1").await.unwrap().unwrap();
    assert_eq!(plugin_status(&stored), Some((2, "open".to_string())));

    assert_eq!(
        repo.apply_plugin_message_state("server-plugin-1", &plugin_state(1, "stale"))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    assert_eq!(
        repo.apply_plugin_message_state("server-plugin-1", &plugin_state(2, "claimed"))
            .await
            .unwrap(),
        OperationApplyResult::Applied,
        "the same version is replaced by the later result"
    );
    let older_copy = repo.get("server-plugin-1").await.unwrap().unwrap();
    assert_eq!(
        repo.apply_plugin_message_state("client-plugin-1", &plugin_state(3, "completed"))
            .await
            .unwrap(),
        OperationApplyResult::Applied,
        "the client id still addresses the acknowledged row"
    );

    // A sync snapshot without the keys and a re-save of an older local copy keep the newer state.
    let mut synced = acked.clone();
    synced.updated_at = 50;
    repo.save_batch(&[synced, older_copy]).await.unwrap();
    repo.update_content("server-plugin-1", acked.encoded_content.clone())
        .await
        .unwrap();
    let after = repo.get("server-plugin-1").await.unwrap().unwrap();
    assert_eq!(plugin_status(&after), Some((3, "completed".to_string())));

    let invalid: flare_im_plugin_sdk_protocol::ui::PluginMessageState =
        serde_json::from_value(serde_json::json!({"version": 9, "values": {"nested": {"a": 1}}}))
            .unwrap();
    assert!(
        repo.apply_plugin_message_state("server-plugin-1", &invalid)
            .await
            .is_err()
    );
}

fn shared_state(version: u64, voters: u64) -> flare_im_plugin_sdk_protocol::state::SharedState {
    serde_json::from_value(serde_json::json!({
        "entity": "poll-1", "version": version, "values": {"voterCount": voters}
    }))
    .unwrap()
}

fn shared_voters(message: &IMMessage) -> Option<(u64, u64)> {
    let state = message.plugin_shared_state(None)?;
    Some((state.version, state.values["voterCount"].as_u64()?))
}

#[tokio::test]
async fn plugin_shared_state_moves_forward_only_and_keeps_the_newer_of_wire_and_local() {
    let repo = make_repo().await;
    let mut pending = text_message("client-shared-1", "conv-plugin", "u1", 0, 1_000, "card");
    pending.client_msg_id = "client-shared-1".to_string();
    pending.status = MessageStatus::Created;
    pending.local_state.sending = true;
    pending.local_state.is_local = true;
    repo.save_batch(std::slice::from_ref(&pending))
        .await
        .unwrap();

    assert_eq!(
        repo.apply_plugin_shared_state("missing", &shared_state(1, 1))
            .await
            .unwrap(),
        OperationApplyResult::NotFound
    );
    assert_eq!(
        repo.apply_plugin_shared_state("client-shared-1", &shared_state(2, 3))
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );
    for stale in [shared_state(2, 9), shared_state(1, 9)] {
        assert_eq!(
            repo.apply_plugin_shared_state("client-shared-1", &stale)
                .await
                .unwrap(),
            OperationApplyResult::IgnoredStale
        );
    }

    // The ACK replaces the optimistic row; the shared layer goes with it.
    let mut acked = pending;
    acked.server_id = "server-shared-1".to_string();
    acked.conversation_seq = 5;
    acked.status = MessageStatus::Persisted;
    acked.attributes.clear();
    repo.update_after_ack("client-shared-1", &acked)
        .await
        .unwrap();
    let stored = repo.get("server-shared-1").await.unwrap().unwrap();
    assert_eq!(shared_voters(&stored), Some((2, 3)));

    // An older snapshot from history loses; a newer one wins and keeps the stored entity.
    let mut synced = acked.clone();
    synced
        .attributes
        .insert("pluginSharedStateJson".into(), r#"{"voterCount":1}"#.into());
    synced
        .attributes
        .insert("pluginSharedStateVersion".into(), "1".into());
    repo.save_batch(std::slice::from_ref(&synced))
        .await
        .unwrap();
    let after = repo.get("server-shared-1").await.unwrap().unwrap();
    assert_eq!(shared_voters(&after), Some((2, 3)));
    synced
        .attributes
        .insert("pluginSharedStateJson".into(), r#"{"voterCount":7}"#.into());
    synced
        .attributes
        .insert("pluginSharedStateVersion".into(), "6".into());
    repo.save_batch(&[synced]).await.unwrap();
    let newer = repo.get("server-shared-1").await.unwrap().unwrap();
    assert_eq!(shared_voters(&newer), Some((6, 7)));
    assert_eq!(newer.attributes["pluginSharedEntity"], "poll-1");
    assert_eq!(
        repo.apply_plugin_shared_state("server-shared-1", &shared_state(5, 0))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale,
        "a version older than the one history delivered is dropped"
    );
}

#[tokio::test]
async fn orphan_reaction_clocks_upgrade_and_survive_reopening_before_message_hydration() {
    let root =
        std::env::temp_dir().join(format!("flare-orphan-reactions-{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&root).await.unwrap();
    let options = SqliteConnectOptions::new()
        .filename(root.join("upgrade.db"))
        .create_if_missing(true);
    let pool = SqlitePool::connect_with(options.clone()).await.unwrap();
    sqlx::query("CREATE TABLE message_reactions(message_server_id TEXT NOT NULL, conversation_id TEXT NOT NULL DEFAULT '', emoji TEXT NOT NULL, user_id TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(message_server_id, emoji, user_id))").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO message_reactions(message_server_id, conversation_id, emoji, user_id) VALUES ('legacy', 'c', '👍', 'legacy-user')").execute(&pool).await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let repo = SqliteMessageRepo::new(pool.clone());
    assert_eq!(
        repo.list_reactions(&["legacy".into()]).await.unwrap()["legacy"][0].user_ids,
        vec!["legacy-user"]
    );
    assert!(
        repo.apply_reaction_event(
            "c",
            "cold",
            "u",
            "👍",
            ReactionAction::Add as i32,
            Some(u64::MAX)
        )
        .await
        .is_err()
    );
    assert_eq!(
        repo.apply_reaction_event(
            "c",
            "cold",
            "u",
            "👍",
            ReactionAction::Remove as i32,
            Some(20)
        )
        .await
        .unwrap(),
        OperationApplyResult::Applied
    );
    assert_eq!(
        repo.apply_reaction_event("c", "cold", "u", "👍", ReactionAction::Add as i32, Some(10))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    assert!(
        !repo
            .list_reactions(&["cold".into()])
            .await
            .unwrap()
            .contains_key("cold")
    );
    drop(repo);
    pool.close().await;

    let pool = SqlitePool::connect_with(options).await.unwrap();
    sqlite_init_schema(&pool).await.unwrap();
    let repo = SqliteMessageRepo::new(pool.clone());
    assert_eq!(
        repo.apply_reaction_event("c", "cold", "u", "👍", ReactionAction::Add as i32, Some(10))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    let mut old = IMMessage {
        server_id: "cold".into(),
        client_msg_id: "local-cold".into(),
        conversation_id: "c".into(),
        ..Default::default()
    };
    old.apply_reaction_change("u", "👍", ReactionAction::Add as i32);
    repo.save_one(&old).await.unwrap();
    assert!(
        repo.get("cold")
            .await
            .unwrap()
            .unwrap()
            .reactions
            .is_empty()
    );
    assert!(
        !repo
            .list_reactions(&["cold".into()])
            .await
            .unwrap()
            .contains_key("cold")
    );
    assert_eq!(
        repo.apply_reaction_event(
            "c",
            "cold",
            "u",
            "👍",
            ReactionAction::Remove as i32,
            Some(20)
        )
        .await
        .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    assert_eq!(
        repo.apply_reaction_event("c", "cold", "u", "👍", ReactionAction::Add as i32, Some(30))
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );
    assert_eq!(
        repo.list_reactions(&["cold".into()]).await.unwrap()["cold"][0].user_ids,
        vec!["u"]
    );
    drop(repo);
    pool.close().await;
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test]
async fn a_text_preview_is_rewritten_only_when_it_changes() {
    let repo = make_repo().await;
    let message = IMMessage {
        server_id: "server-preview-1".to_string(),
        client_msg_id: "client-preview-1".to_string(),
        conversation_id: "conv-preview".to_string(),
        sender_id: "u1".to_string(),
        text_preview: r#"{"k":"im.preview.custom","a":{"d":"[Calls] 语音通话"}}"#.to_string(),
        ..Default::default()
    };
    repo.save_batch(std::slice::from_ref(&message))
        .await
        .unwrap();
    let preview = r#"{"k":"im.preview.custom","a":{"d":"[Calls] 语音通话","pv":{"en-US":"[Call] Voice call"}}}"#;
    assert_eq!(
        repo.update_text_preview("missing", preview).await.unwrap(),
        OperationApplyResult::NotFound
    );
    for (id, expected) in [
        ("server-preview-1", OperationApplyResult::Applied),
        ("client-preview-1", OperationApplyResult::IgnoredStale),
    ] {
        assert_eq!(
            repo.update_text_preview(id, preview).await.unwrap(),
            expected
        );
    }
    let stored = repo.get("server-preview-1").await.unwrap().unwrap();
    assert_eq!(stored.text_preview, preview);
}
