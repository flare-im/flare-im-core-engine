use super::*;
use flare_im_core_protocol::common::{
    AppCardContent, Message, MessageContent, message_content::Content,
};

fn posted_card(id: &str, summary: &str) -> IMMessage {
    let envelope = serde_json::json!({
        "pluginId": "example", "contributionId": "example.card", "schemaVersion": 1,
        "displayName": "示例", "summary": summary,
        "payload": {"detail": "unlisted-value", "closed": true}
    });
    IMMessage::try_from(Message {
        server_id: id.into(),
        client_msg_id: format!("client-{id}"),
        conversation_id: "room".into(),
        sender_id: "peer".into(),
        message_type: MessageType::AppCard.into(),
        content: Some(MessageContent {
            content: Some(Content::AppCard(AppCardContent {
                app_id: "example".into(),
                card_type: "flare.plugin.message.v1".into(),
                payload_schema: "flare.plugin.message/v1".into(),
                payload: serde_json::to_vec(&envelope).unwrap(),
                ..Default::default()
            })),
        }),
        ..Default::default()
    })
    .unwrap()
}

#[tokio::test]
async fn card_search_matches_public_summary_for_short_and_fts_queries() {
    let repo = make_repo().await;
    let mut encoded = posted_card("second", "G4Note-C");
    encoded.content = None;
    repo.save_batch(&[posted_card("first", "G3Note-B"), encoded])
        .await
        .unwrap();

    assert_eq!(repo.search("示例", 20).await.unwrap().len(), 2);
    let hits = repo.search("G3Note", 20).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].server_id, "first");
    assert_eq!(repo.search("note", 20).await.unwrap().len(), 2);
    assert_eq!(
        repo.search_in_conversation("room", "Note", 20)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(repo.search("unlisted-value", 20).await.unwrap().is_empty());
}

#[tokio::test]
async fn card_search_reindexes_v7_on_open_without_replaying_messages() {
    let repo = make_repo().await;
    let card = posted_card("stored", "G3Note-B");
    let original = card.encoded_content.clone();
    let text = text_message("plain", "room", "peer", 1, 1000, "unchanged");
    repo.save_batch(&[card, text]).await.unwrap();
    sqlx::query(
        "UPDATE messages_fts SET text = 'flare.plugin.message.v1' WHERE server_id = 'stored'",
    )
    .execute(&repo.pool)
    .await
    .unwrap();
    sqlx::query("PRAGMA user_version = 7")
        .execute(&repo.pool)
        .await
        .unwrap();
    assert!(repo.search("Note", 20).await.unwrap().is_empty());
    assert_eq!(repo.search("示例", 20).await.unwrap().len(), 1);

    sqlite_init_schema(&repo.pool).await.unwrap();
    let hits = repo.search("Note", 20).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].encoded_content, original);
    assert_eq!(repo.search("unchanged", 20).await.unwrap().len(), 1);
    assert!(repo.search("unlisted-value", 20).await.unwrap().is_empty());
    sqlite_init_schema(&repo.pool).await.unwrap();
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM messages_fts WHERE server_id = 'stored'")
            .fetch_one(&repo.pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn card_search_migrates_multiple_pages_without_indexing_recalled_cards() {
    let repo = make_repo().await;
    let cards = (0..66)
        .map(|index| posted_card(&format!("row-{index}"), "visible-heading"))
        .collect::<Vec<_>>();
    // Keep fixture writes inline so no deferred indexer races the migration.
    for batch in cards.chunks(20) {
        repo.save_batch(batch).await.unwrap();
    }
    repo.update_status("row-1", MessageStatus::Recalled)
        .await
        .unwrap();
    sqlx::query("DELETE FROM messages_fts")
        .execute(&repo.pool)
        .await
        .unwrap();
    sqlx::query("PRAGMA user_version = 7")
        .execute(&repo.pool)
        .await
        .unwrap();

    sqlite_init_schema(&repo.pool).await.unwrap();
    let hits = repo.search("heading", 100).await.unwrap();
    assert_eq!(hits.len(), 65);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM messages_fts WHERE server_id = 'row-1'")
            .fetch_one(&repo.pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
}
