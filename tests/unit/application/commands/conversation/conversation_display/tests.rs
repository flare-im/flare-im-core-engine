use super::{
    ConversationDisplayProjectionApplier, ConversationDisplaySnapshot, resolve_display_name,
};
use crate::domain::Conversation;
use crate::domain::conversation::model::ConversationType;
use crate::domain::{ConversationReader, ConversationWriter, UserProfile, UserWriter};
use crate::infrastructure::persistence::in_memory_im_provider;

#[test]
fn the_business_name_is_stored_as_given() {
    assert_eq!(
        resolve_display_name(Some(" 研发群 "), "g1", "cid"),
        "研发群"
    );
}

#[test]
fn without_a_name_nothing_is_stored() {
    assert_eq!(resolve_display_name(None, "u2", "cid"), "");
    assert_eq!(resolve_display_name(Some("  "), "u2", "cid"), "");
    assert_eq!(resolve_display_name(None, "", ""), "");
}

#[test]
fn an_id_is_never_stored_as_a_name() {
    assert_eq!(resolve_display_name(Some("u2"), "u2", "cid"), "");
    assert_eq!(resolve_display_name(Some("cid"), "u2", "cid"), "");
}

/// 单聊的名字来自对端人名的读取时投影：资料名、备注都不写进名字列。
#[tokio::test]
async fn single_chat_snapshot_stores_neither_the_profile_name_nor_the_remark() {
    let stores = in_memory_im_provider();
    stores
        .user_profiles_writer_or_memory()
        .save_batch(&[UserProfile::new("u2").with_nickname("Bob")])
        .await
        .unwrap();
    let mut snapshot = ConversationDisplaySnapshot::new("1A_cid", ConversationType::Single, "u2");
    snapshot.remark = Some("好友备注".to_string());
    snapshot.create_if_missing = true;
    ConversationDisplayProjectionApplier::apply(
        &crate::runtime::executor::PlatformClock,
        &stores.store_ports(),
        snapshot,
    )
    .await
    .unwrap();
    let stored = stores.conversations.get("1A_cid").await.unwrap().unwrap();
    assert_eq!(stored.display_name, "");
    assert_eq!(stored.account.remark.as_deref(), Some("好友备注"));
}

#[tokio::test]
async fn a_snapshot_name_equal_to_the_channel_id_is_not_stored() {
    let stores = in_memory_im_provider();
    let mut snapshot = ConversationDisplaySnapshot::new("2A_cid", ConversationType::Group, "g1");
    snapshot.display_name = "g1".to_string();
    snapshot.create_if_missing = true;
    ConversationDisplayProjectionApplier::apply(
        &crate::runtime::executor::PlatformClock,
        &stores.store_ports(),
        snapshot,
    )
    .await
    .unwrap();
    let stored = stores.conversations.get("2A_cid").await.unwrap().unwrap();
    assert_eq!(stored.display_name, "");
}

#[tokio::test]
async fn an_empty_snapshot_name_keeps_the_stored_business_name() {
    let stores = in_memory_im_provider();
    stores
        .conversations
        .save_one(&Conversation {
            conversation_id: "2A_cid".to_string(),
            conversation_type: ConversationType::Group,
            channel_id: "g1".to_string(),
            display_name: "研发群".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut snapshot = ConversationDisplaySnapshot::new("2A_cid", ConversationType::Group, "g1");
    snapshot.members_count = Some(9);
    ConversationDisplayProjectionApplier::apply(
        &crate::runtime::executor::PlatformClock,
        &stores.store_ports(),
        snapshot,
    )
    .await
    .unwrap();
    let stored = stores.conversations.get("2A_cid").await.unwrap().unwrap();
    assert_eq!(stored.display_name, "研发群");
    assert_eq!(stored.members_count, 9);
}
