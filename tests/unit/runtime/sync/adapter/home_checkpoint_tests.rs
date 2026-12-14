use super::super::coverage_tests::new_adapter;
use super::*;
use crate::domain::Conversation;

#[tokio::test]
async fn offline_summary_rebuilds_an_adopted_account_cursor_after_the_list_completes() {
    let (adapter, stores) = new_adapter().await;
    let user = adapter.current_user_id().await;
    let run = SyncRunContext::initial_login();
    // Hold remote pushes in the normal coalescing queue for inspection.
    adapter.remote_cursor_worker.set(()).unwrap();
    let critical_key = critical_event_cursor_key("c1");
    adapter
        .sync_apply_use_case
        .save_watermarks(
            &user,
            &[
                (CONVERSATION_CURSOR_KEY.into(), 9_000),
                (critical_key.clone(), 1),
            ],
        )
        .await
        .unwrap();
    // An empty database still takes the cold-start bundle.
    assert_eq!(adapter.select_summary_cursor(&user).await.unwrap(), "");
    let mut summary = Conversation::from_conversation_id("c1".to_owned());
    summary.max_seq = 1;
    stores.conversations.save_one(&summary).await.unwrap();
    assert_eq!(adapter.select_summary_cursor(&user).await.unwrap(), "0");

    summary.max_seq = 3;
    summary.updated_at = 8_000;
    let page = ConversationsPage {
        conversations: vec![summary],
        next_cursor: "8000|c1".into(),
        ..Default::default()
    };
    let applied = adapter
        .sync_apply_use_case
        .apply_conversations(&user, &page)
        .await
        .unwrap();
    assert_eq!(applied.message_sync_conversation_ids, ["c1"]);
    assert_eq!(adapter.local_summary_cursor_ms(&user).await.unwrap(), None);
    let watermark = cursor_watermark_ms(&page.next_cursor);
    adapter
        .finish_home_sync(&user, &run, watermark, 1)
        .await
        .unwrap();
    assert_eq!(
        adapter.local_summary_cursor_ms(&user).await.unwrap(),
        Some(8_000)
    );
    assert_eq!(
        adapter.local_summary_cursor_ms("other").await.unwrap(),
        None
    );
    let critical = stores
        .cursors
        .get_conversation_cursor(&user, &critical_key)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(critical.last_seq, 1);
    let queued = adapter.remote_cursor_flush.pending.lock().await;
    assert_eq!(queued.get(CONVERSATION_CURSOR_KEY), Some(&8_000));
    assert!(!queued.contains_key(LOCAL_SUMMARY_CURSOR_KEY));
}
