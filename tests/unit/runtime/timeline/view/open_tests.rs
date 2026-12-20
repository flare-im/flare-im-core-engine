//! Opening shows locally available history while resolving an unknown latest range.

use std::sync::atomic::Ordering;
use std::time::Duration;

use flare_im_core_protocol::common::{
    SingleConversationSyncRes, SyncSliceItem, SyncTombstoneItem,
    sync_slice_item::Payload as ItemPayload,
};

use super::harness::{CONVERSATION, Harness, Req, Setup, proto, row, seqs};
use crate::domain::{
    CloseViewRequest, OpenTimelineViewRequest, TimelineViewRequest, ViewOpenResponse,
};
use crate::domain::{PendingSendVo, SeqRange, SyncCursorVo};
use crate::error::{CoreSdkError, ErrorCode};
use crate::events::{MessageEvent, SdkEvent};

async fn cached_gap() -> Harness {
    Harness::new(Setup {
        page_size: 40,
        max_seq: 17,
        visible_after_seq: 0,
        server: &[[1, 4], [7, 7], [10, 10], [13, 13], [15, 15], [17, 17]],
        local: &[[1, 4], [7, 7], [10, 10], [13, 13], [15, 15], [17, 17]],
        coverage: &[[1, 16], [18, 18]],
    })
    .await
}

async fn wait_attached(h: &Harness) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !h.state().await.attached_to_latest {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the open view receives the repaired history");
    h.settle().await;
}

fn proof_page(seq: u64) -> SingleConversationSyncRes {
    SingleConversationSyncRes {
        conversation_id: CONVERSATION.into(),
        items: vec![SyncSliceItem {
            conversation_seq: seq,
            payload: Some(ItemPayload::Tombstone(SyncTombstoneItem {
                tombstone_id: format!("{CONVERSATION}:{seq}"),
                reason: None,
            })),
            ..Default::default()
        }],
        has_more: true,
        ..Default::default()
    }
}

fn message_page(seq: u64) -> SingleConversationSyncRes {
    SingleConversationSyncRes {
        conversation_id: CONVERSATION.into(),
        items: vec![SyncSliceItem {
            conversation_seq: seq,
            payload: Some(ItemPayload::Message(proto(seq))),
            ..Default::default()
        }],
        has_more: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn opening_repairs_the_cached_message_below_an_empty_event_only_latest_range() {
    let h = cached_gap().await;
    h.stores
        .cursors
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "me".into(),
            conversation_id: CONVERSATION.into(),
            last_seq: 18,
            synced_at: 1,
        })
        .await
        .unwrap();

    h.open().await;
    wait_attached(&h).await;
    let expected = vec![1, 2, 3, 4, 7, 10, 13, 15, 17];
    assert_eq!(h.window().await, (expected.clone(), false));
    assert_eq!(h.server.take_requests(), vec![Req::Before(18, 40)]);
    assert_eq!(h.coverage().await, vec![[1, 18]]);
    assert_eq!(
        h.stores
            .cursors
            .get_conversation_cursor("me", CONVERSATION)
            .await
            .unwrap()
            .unwrap()
            .last_seq,
        18,
        "opening history never rewinds or advances the synchronization cursor"
    );

    // Leaving/re-entering, including returning from a plugin, must show the repaired cache
    // immediately and must not duplicate rows or perform a second history request.
    for _ in 0..3 {
        h.view
            .close(CloseViewRequest {
                view_id: h.view_id(),
            })
            .await
            .unwrap();
        h.open().await;
        assert_eq!(h.window().await, (expected.clone(), false));
    }
    assert!(h.server.take_requests().is_empty());
    assert_eq!(h.server.cursor_syncs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn opening_shows_cached_history_and_pending_rows_while_backfill_is_blocked() {
    let h = cached_gap().await;
    h.send("pending-same-key").await;
    let (started, fetching) = tokio::sync::oneshot::channel();
    let (release, blocked) = tokio::sync::oneshot::channel();
    *h.server.after_backfill.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            started.send(()).unwrap();
            blocked.await.unwrap();
            Ok(())
        })
    }));

    tokio::time::timeout(std::time::Duration::from_secs(1), h.open())
        .await
        .expect("opening must not wait for the backfill");
    assert_eq!(h.state().await.pending, vec!["client:pending-same-key"]);
    assert_eq!(h.state().await.seqs, vec![17]);
    assert!(!h.state().await.attached_to_latest);
    tokio::time::timeout(std::time::Duration::from_secs(1), fetching)
        .await
        .expect("the history backfill starts in the background")
        .unwrap();
    release.send(()).unwrap();

    wait_attached(&h).await;
    assert_eq!(h.state().await.seqs, vec![1, 2, 3, 4, 7, 10, 13, 15, 17]);
    assert_eq!(h.state().await.pending, vec!["client:pending-same-key"]);
    assert!(h.server.take_requests().contains(&Req::Before(18, 40)));
}

#[tokio::test]
async fn proof_only_tail_pages_unlock_existing_rows_without_a_message_arrival_event() {
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 12]],
        local: &[[1, 12]],
        coverage: &[[1, 12], [18, 18]],
    })
    .await;
    h.server.backfill_pages.lock().unwrap().extend([
        Ok(proof_page(17)),
        Ok(proof_page(15)),
        Ok(proof_page(13)),
    ]);
    h.open().await;
    wait_attached(&h).await;
    assert_eq!(h.window().await, (seqs(1, 12), false));
    assert_eq!(h.coverage().await, vec![[1, 18]]);
    assert_eq!(
        h.server.take_requests(),
        vec![
            Req::Before(18, 40),
            Req::Before(17, 40),
            Req::Before(15, 40)
        ]
    );
    assert!(
        !h.take_updates().is_empty(),
        "proof changes the open view even without a message-arrival event"
    );
}

#[tokio::test]
async fn unknown_empty_history_returns_local_first_and_bounds_background_repair() {
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 12]],
        local: &[],
        coverage: &[[1, 12], [18, 18]],
    })
    .await;
    h.server.backfill_pages.lock().unwrap().extend([
        Ok(proof_page(17)),
        Ok(proof_page(16)),
        Ok(proof_page(15)),
    ]);
    let (started, fetching) = tokio::sync::oneshot::channel();
    let (release, blocked) = tokio::sync::oneshot::channel();
    *h.server.after_backfill.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            started.send(()).unwrap();
            blocked.await.unwrap();
            Ok(())
        })
    }));
    tokio::time::timeout(Duration::from_secs(1), h.open())
        .await
        .expect("latest open only reads local state");
    tokio::time::timeout(Duration::from_secs(1), fetching)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(h.window().await, (vec![], true));
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while h.view.inner.foreground_pull.lock().contains(CONVERSATION) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(h.server.take_requests().len(), 3);
    assert_eq!(h.window().await, (vec![], true));
    h.load_older().await.unwrap();
    assert_eq!(h.window().await, (seqs(1, 12), false));
}

#[tokio::test]
async fn opening_an_uncovered_anchor_returns_before_backfill_and_publishes_the_anchor() {
    let h = Harness::new(Setup {
        page_size: 4,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 18]],
        local: &[],
        coverage: &[],
    })
    .await;
    let (started, fetching) = tokio::sync::oneshot::channel();
    let (release, blocked) = tokio::sync::oneshot::channel();
    *h.server.after_backfill.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            started.send(()).unwrap();
            blocked.await.unwrap();
            Ok(())
        })
    }));
    tokio::time::timeout(Duration::from_secs(1), h.open_around(None, Some(10)))
        .await
        .expect("anchored open only reads local state")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), fetching)
        .await
        .unwrap()
        .unwrap();
    let state = h.state().await;
    assert!(state.anchor_key.is_none());
    assert!(!state.attached_to_latest);
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while h.state().await.anchor_key.is_none() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the anchored snapshot is published");
    h.settle().await;
    assert_eq!(h.state().await.anchor_key.as_deref(), Some("server:s10"));
    assert!(
        h.take_updates()
            .iter()
            .any(|update| update.snapshot.is_some())
    );
}

#[tokio::test]
async fn reconnect_retries_an_offline_anchor_even_while_the_first_request_is_finishing() {
    use super::AnchorPullState;
    use crate::domain::link::event::{ConnectionPhase, ConnectionStatus};
    use crate::events::ConnectionEvent;

    let h = Harness::new(Setup {
        page_size: 4,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 18]],
        local: &[],
        coverage: &[],
    })
    .await;
    h.server.offline.store(true, Ordering::SeqCst);
    let (started, fetching) = tokio::sync::oneshot::channel();
    let (release, blocked) = tokio::sync::oneshot::channel();
    *h.server.after_backfill.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            started.send(()).unwrap();
            blocked.await.unwrap();
            Ok(())
        })
    }));
    h.open_around(None, Some(10)).await.unwrap();
    let view_id = h.view_id();
    tokio::time::timeout(Duration::from_secs(2), fetching)
        .await
        .unwrap()
        .unwrap();
    assert!(h.state().await.seqs.is_empty());

    h.server.offline.store(false, Ordering::SeqCst);
    let mut status = ConnectionStatus::idle(false);
    status.phase = ConnectionPhase::Online;
    h.bus
        .publish(SdkEvent::Connection(ConnectionEvent::Status(status)));
    tokio::time::timeout(Duration::from_secs(2), async {
        while !h
            .view
            .with_timeline(&view_id, |view| {
                view.pending_anchor
                    .as_ref()
                    .is_some_and(|pending| pending.state == AnchorPullState::RetryAfterCurrent)
            })
            .await
            .unwrap()
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("online transition queues the retry");
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while h.state().await.anchor_key.is_none() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the original view receives its anchor after reconnect");

    h.settle().await;
    assert_eq!(h.state().await.anchor_key.as_deref(), Some("server:s10"));
    assert_eq!(
        h.server.take_requests(),
        vec![
            Req::Before(11, 2),
            Req::After(10, 2),
            Req::Before(11, 2),
            Req::After(10, 2),
        ]
    );
}

#[tokio::test]
async fn unsuccessful_and_slow_opens_do_not_take_foreground_priority() {
    use crate::domain::TimelineAnchor;
    use crate::domain::sync::model::ConvergencePriority::{P0Foreground, P3Ambient};

    let h = cached_gap().await;
    let (old_id, old_order) = h.view.next_view_id("timeline");
    h.open().await;
    let failed = h
        .view
        .open_timeline(OpenTimelineViewRequest {
            conversation_id: "".into(),
            message_limit: 4,
            anchor: Some(TimelineAnchor {
                message_id: Some("unknown".into()),
                seq: None,
            }),
        })
        .await
        .unwrap_err();
    assert_eq!(failed.code(), Some(ErrorCode::MessageNotFound));
    let attention = &h.view.inner.attention;
    assert_eq!(
        attention.snapshot().priority_for_conversation(CONVERSATION),
        P0Foreground
    );

    let window = h.view.latest_window("slow", 4).await.unwrap();
    assert!(
        h.view
            .register_timeline(
                old_id,
                super::TimelineViewRegistration {
                    page_size: 4,
                    order: old_order,
                    revision: 1,
                    freshness: Default::default(),
                    window,
                    cached_open: false,
                    pending_anchor: None,
                }
            )
            .await
    );
    assert_eq!(
        attention.snapshot().priority_for_conversation(CONVERSATION),
        P0Foreground
    );
    assert_eq!(
        attention.snapshot().priority_for_conversation("slow"),
        P3Ambient
    );
    h.view
        .close(CloseViewRequest {
            view_id: h.view_id(),
        })
        .await
        .unwrap();
    assert_eq!(
        attention.snapshot().priority_for_conversation(CONVERSATION),
        P3Ambient
    );
}

#[tokio::test]
async fn foreground_sync_publishes_a_checkpoint_even_when_no_rows_change() {
    use crate::domain::SyncCursorWriter;
    use crate::domain::timeline::model::TimelineSyncScope;

    let h = Harness::new(Setup {
        page_size: 4,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 18]],
        local: &[[15, 18]],
        coverage: &[[15, 18]],
    })
    .await;
    let (release, blocked) = tokio::sync::oneshot::channel();
    *h.server.foreground.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            blocked.await.unwrap();
            Ok(())
        })
    }));

    h.open().await;
    assert_eq!(h.host.lock().unwrap().freshness, Some(Default::default()));
    h.stores
        .cursors
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "me".into(),
            conversation_id: TimelineSyncScope::Conversation(CONVERSATION).checkpoint_key(),
            last_seq: 18,
            synced_at: 100,
        })
        .await
        .unwrap();
    release.send(()).unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        while h.view.inner.foreground_pull.lock().contains(CONVERSATION) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    h.settle().await;
    assert_eq!(h.state().await.seqs, seqs(15, 18));
    let freshness = h.host.lock().unwrap().freshness.unwrap();
    assert_eq!(freshness.local_version, Some(18));
    assert_eq!(freshness.last_synced_at, Some(100));
    assert!(freshness.first_sync_complete);
}

#[tokio::test]
async fn snapshot_keeps_its_checkpoint_until_the_updated_rows_are_committed() {
    use crate::domain::message::model::MessageStatus;
    use crate::domain::timeline::model::TimelineSyncScope;
    use crate::domain::{MessageWriter, SyncCursorWriter, ViewSnapshot};

    let h = Harness::new(Setup {
        page_size: 4,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 18]],
        local: &[[15, 18]],
        coverage: &[[15, 18]],
    })
    .await;
    let (release, blocked) = tokio::sync::oneshot::channel();
    *h.server.foreground.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            blocked.await.unwrap();
            Ok(())
        })
    }));
    h.open().await;
    h.stores
        .messages
        .update_status("s18", MessageStatus::Recalled)
        .await
        .unwrap();
    h.stores
        .cursors
        .save_conversation_cursor(&SyncCursorVo {
            user_id: "me".into(),
            conversation_id: TimelineSyncScope::Conversation(CONVERSATION).checkpoint_key(),
            last_seq: 18,
            synced_at: 100,
        })
        .await
        .unwrap();

    let snapshot = || {
        h.view.timeline_snapshot(TimelineViewRequest {
            view_id: h.view_id(),
        })
    };
    let before = snapshot().await.unwrap();
    let ViewSnapshot::Timeline(old) = before.snapshot else {
        panic!("expected timeline")
    };
    assert_eq!(old.freshness, Some(Default::default()));
    assert!(!old.messages.last().unwrap().is_recalled);

    h.view
        .reread_windows(&super::ViewRefreshTarget::conversation(CONVERSATION))
        .await;
    let after = snapshot().await.unwrap();
    let ViewSnapshot::Timeline(new) = after.snapshot else {
        panic!("expected timeline")
    };
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(new.freshness.unwrap().local_version, Some(18));
    assert!(new.messages.last().unwrap().is_recalled);
    h.settle().await;
    assert_eq!(
        h.take_updates().len(),
        1,
        "publish the rows and waterline together"
    );
    release.send(()).unwrap();
}

#[tokio::test]
async fn anchor_backfill_cannot_replace_the_window_after_a_jump_to_latest() {
    let h = Harness::new(Setup {
        page_size: 4,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 18]],
        local: &[[15, 18]],
        coverage: &[[15, 18]],
    })
    .await;
    let (started, fetching) = tokio::sync::oneshot::channel();
    let (release, blocked) = tokio::sync::oneshot::channel();
    let (returned, returning) = tokio::sync::oneshot::channel();
    *h.server.after_backfill.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            started.send(()).unwrap();
            blocked.await.unwrap();
            returned.send(()).unwrap();
            Ok(())
        })
    }));

    tokio::time::timeout(Duration::from_secs(1), h.open_around(None, Some(10)))
        .await
        .expect("anchored open only reads local state")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), fetching)
        .await
        .unwrap()
        .unwrap();
    let jumped = h.jump_to_latest().await;
    assert_eq!(h.state().await.seqs, seqs(15, 18));
    h.take_updates();

    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(1), returning)
        .await
        .unwrap()
        .unwrap();
    assert!(h.coverage().await.contains(&[9, 12]));
    h.settle().await;
    let state = h.state().await;
    assert_eq!(state.seqs, seqs(15, 18));
    assert!(state.anchor_key.is_none());
    assert_eq!(state.revision, jumped.revision);
    assert!(h.take_updates().is_empty());
}

#[tokio::test]
async fn an_offline_first_screen_keeps_cached_history_and_failed_sends() {
    let h = cached_gap().await;
    h.send("pending-offline").await;
    h.server.offline.store(true, Ordering::SeqCst);
    h.open().await;
    h.view
        .reread_windows(&super::ViewRefreshTarget::conversation(CONVERSATION))
        .await;
    assert_eq!(h.state().await.pending, vec!["client:pending-offline"]);
    assert_eq!(h.state().await.seqs, vec![17]);
    assert!(h.state().await.has_older);
}

#[tokio::test]
async fn an_older_gap_failure_keeps_a_materialized_latest_row_in_the_first_snapshot() {
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 12], [17, 17]],
        local: &[[1, 12], [17, 17]],
        coverage: &[[1, 12], [18, 18]],
    })
    .await;
    h.server.backfill_pages.lock().unwrap().extend([
        Ok(message_page(17)),
        Err(CoreSdkError::localized(ErrorCode::NetworkError, "offline")),
    ]);
    h.open().await;
    wait_attached(&h).await;
    assert_eq!(
        h.window().await,
        (vec![17], true),
        "never cross the older gap or discard valid latest history"
    );
    assert_eq!(h.server.take_requests().len(), 2);
    h.load_older().await.unwrap();
    assert_eq!(h.window().await, ([seqs(1, 12), vec![17]].concat(), false));
}

#[tokio::test]
async fn a_live_push_during_a_failed_bootstrap_is_re_read_and_does_not_cross_the_gap() {
    let h = cached_gap().await;
    h.server.offline.store(true, Ordering::SeqCst);
    let stores = h.stores.clone();
    *h.server.after_backfill.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move { stores.messages.save_batch(&[row(19)]).await })
    }));
    h.open().await;
    wait_attached(&h).await;
    assert_eq!(h.window().await, (vec![19], true));
    assert!(h.coverage().await.iter().all(|range| range != &[1, 18]));
    assert_eq!(h.server.take_requests(), vec![Req::Before(18, 40)]);
}

#[tokio::test]
async fn true_empty_and_fully_hidden_history_do_not_backfill() {
    for (max_seq, floor, local, coverage) in [
        (0, 0, vec![], vec![]),
        (18, 18, vec![[1, 17]], vec![[18, 18]]),
    ] {
        let h = Harness::new(Setup {
            page_size: 40,
            max_seq,
            visible_after_seq: floor,
            server: &[],
            local: &local,
            coverage: &coverage,
        })
        .await;
        h.open().await;
        assert_eq!(h.window().await, (vec![], false));
        assert!(h.server.take_requests().is_empty());
    }
}

#[tokio::test]
async fn an_empty_last_server_page_can_prove_the_conversation_truly_empty() {
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[],
        local: &[],
        coverage: &[[18, 18]],
    })
    .await;
    h.open().await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while h.state().await.has_older {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("proof-only backfill clears hasOlder");
    h.settle().await;
    assert_eq!(h.window().await, (vec![], false));
    assert_eq!(h.coverage().await, vec![[1, 18]]);
    assert_eq!(h.server.take_requests(), vec![Req::Before(18, 40)]);
}

#[tokio::test]
async fn an_anchor_window_is_not_replaced_by_latest_bootstrap() {
    let h = Harness::new(Setup {
        page_size: 4,
        max_seq: 18,
        visible_after_seq: 0,
        server: &[[1, 16]],
        local: &[[1, 16]],
        coverage: &[[1, 16], [18, 18]],
    })
    .await;
    h.open_around(Some("s3"), None).await.unwrap();
    assert_eq!(h.state().await.anchor_key.as_deref(), Some("server:s3"));
    assert!(!h.state().await.attached_to_latest);
    assert!(h.server.take_requests().is_empty());
}

#[tokio::test]
async fn foreground_completion_delivers_a_write_whose_event_preceded_view_registration() {
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 17,
        visible_after_seq: 0,
        server: &[[1, 17]],
        local: &[[1, 17]],
        coverage: &[[1, 17]],
    })
    .await;
    let view = h.view.clone();
    let stores = h.stores.clone();
    *h.reads.after_read.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            assert!(view.inner.views.read().await.timelines.is_empty());
            let message = row(18);
            stores
                .messages
                .save_batch(std::slice::from_ref(&message))
                .await?;
            // Deliberately process the event while there is no registered view. No later
            // message event exists to rescue this opening, and the foreground sync is a no-op.
            view.refresh_open_views(
                super::view_refresh_plan(&SdkEvent::Message(MessageEvent::Received {
                    message: Box::new(message),
                }))
                .unwrap(),
            )
            .await;
            Ok(())
        })
    }));
    let mut events = h.bus.subscribe_raw();
    h.open().await;
    // The host subscribes before open, like FlareOpenTimeline, and must observe the repair
    // through view.updated; a snapshot read or a user load-older is not the recovery path.
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if h.state().await.seqs.last() == Some(&18) {
                h.settle().await;
                break;
            }
            let _ = events.recv().await.unwrap();
        }
    })
    .await
    .expect("foreground completion must repair the opening race");
    assert_eq!(h.window().await, (seqs(1, 18), false));
    assert!(h.server.take_requests().is_empty());
    assert!(
        h.take_updates()
            .iter()
            .any(|update| update.view_id == h.view_id())
    );
}

#[tokio::test]
async fn foreground_pull_and_pending_send_order_keep_the_same_snapshot_revision() {
    async fn snapshot(
        local: &'static [[u64; 2]],
        pull_first: bool,
        enqueue_during_read: bool,
    ) -> (ViewOpenResponse, Vec<u64>) {
        let h = Harness::new(Setup {
            page_size: 20,
            max_seq: local.last().map_or(0, |range| range[1]),
            visible_after_seq: 0,
            server: local,
            local,
            coverage: local,
        })
        .await;
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        *h.server.foreground.lock().unwrap() = Some(Box::new(move || {
            Box::pin(async move {
                release_rx.await.unwrap();
                Ok(())
            })
        }));
        h.open().await;
        assert_eq!(h.state().await.revision, 1);

        let mut pending = row(0);
        pending.client_msg_id = "pending-1".into();
        pending.server_id = pending.client_msg_id.clone();
        pending.sender_id = "me".into();
        pending.local_state.is_local = true;
        pending.local_state.sending = true;
        pending.local_state.sort_ts = 1;
        let outgoing = h.stores.outgoing.clone().unwrap();
        let optimistic = pending.clone();
        let enqueue = async move {
            let entry = PendingSendVo {
                client_msg_id: optimistic.client_msg_id.clone(),
                conversation_id: optimistic.conversation_id.clone(),
                message: optimistic.clone(),
                enqueued_at_ms: 1,
            };
            outgoing.enqueue_send(&optimistic, &entry).await
        };
        if enqueue_during_read {
            // Commit the message and its summary after the foreground page has been read.
            *h.reads.after_read.lock().unwrap() = Some(Box::new(move || Box::pin(enqueue)));
        } else {
            enqueue.await.unwrap();
        }
        let event = SdkEvent::Message(MessageEvent::ReceivedBatch {
            messages: vec![pending],
        });
        let finish_pull = async {
            release_tx.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                while h.view.inner.foreground_pull.lock().contains(CONVERSATION) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("foreground refresh completes");
            h.settle().await;
        };
        if pull_first {
            finish_pull.await;
            assert_eq!(h.state().await.pending, ["client:pending-1"]);
            h.refresh(event).await;
        } else {
            h.refresh(event).await;
            finish_pull.await;
        }
        assert_eq!(h.state().await.pending, ["client:pending-1"]);
        let result = h
            .view
            .timeline_snapshot(TimelineViewRequest {
                view_id: h.view_id(),
            })
            .await
            .unwrap();
        let revisions = h
            .take_updates()
            .iter()
            .map(|update| update.revision)
            .collect();
        (result, revisions)
    }

    for local in [&[][..], &[[1, 1]][..]] {
        let (event_first, updates) = snapshot(local, false, false).await;
        let expected = serde_json::to_value(event_first.snapshot).unwrap();
        assert_eq!((event_first.revision, updates), (2, vec![2]));
        for enqueue_during_read in [false, true] {
            let (pull_first, updates) = snapshot(local, true, enqueue_during_read).await;
            assert_eq!(serde_json::to_value(pull_first.snapshot).unwrap(), expected);
            assert_eq!((pull_first.revision, updates), (2, vec![2]));
        }
    }
}

#[tokio::test]
async fn newly_discovered_foreground_history_is_repaired_after_registration() {
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 0,
        visible_after_seq: 0,
        server: &[[17, 17]],
        local: &[],
        coverage: &[],
    })
    .await;
    let view = h.view.clone();
    let stores = h.stores.clone();
    *h.server.foreground.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            assert_eq!(view.inner.views.read().await.timelines.len(), 1);
            let mut conversation = stores.conversations.get(CONVERSATION).await?.unwrap();
            conversation.max_seq = 17;
            stores.conversations.save_one(&conversation).await?;
            let message = row(17);
            stores
                .messages
                .save_batch(std::slice::from_ref(&message))
                .await?;
            stores
                .timeline_coverage
                .add(CONVERSATION, SeqRange::new(18, 18).unwrap())
                .await?;
            view.refresh_open_views(
                super::view_refresh_plan(&SdkEvent::Message(MessageEvent::Received {
                    message: Box::new(message),
                }))
                .unwrap(),
            )
            .await;
            Ok(())
        })
    }));
    let mut events = h.bus.subscribe_raw();
    h.open().await;
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if h.state().await.seqs == vec![17] {
                h.settle().await;
                break;
            }
            let _ = events.recv().await.unwrap();
        }
    })
    .await
    .expect("the foreground repair cannot depend on another message event");
    assert_eq!(h.window().await, (vec![17], false));
    assert_eq!(h.server.take_requests(), vec![Req::Before(18, 40)]);
}

#[tokio::test]
async fn an_older_slow_open_cannot_replace_a_newer_same_conversation_view() {
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 17,
        visible_after_seq: 0,
        server: &[[1, 17]],
        local: &[],
        coverage: &[[18, 18]],
    })
    .await;
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    *h.server.after_backfill.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            started_tx.send(()).unwrap();
            release_rx.await.unwrap();
            Ok(())
        })
    }));
    let older_view = h.view.clone();
    let older = tokio::spawn(async move {
        older_view
            .open_timeline(OpenTimelineViewRequest {
                conversation_id: CONVERSATION.into(),
                message_limit: 40,
                anchor: None,
            })
            .await
            .unwrap()
    });
    started_rx.await.unwrap();
    h.open().await;
    let newest_id = h.view_id();
    release_tx.send(()).unwrap();
    let late = older.await.unwrap();
    {
        let views = h.view.inner.views.read().await;
        assert!(views.timelines.contains_key(&newest_id));
        assert!(!views.timelines.contains_key(&late.view_id));
        assert_eq!(views.timelines.len(), 1);
    }
    let closed = h
        .view
        .close(CloseViewRequest {
            view_id: late.view_id,
        })
        .await
        .unwrap();
    assert!(!closed.closed, "closing the superseded opening is harmless");
    assert!(
        h.view
            .inner
            .views
            .read()
            .await
            .timelines
            .contains_key(&newest_id)
    );
}

#[tokio::test]
async fn b01_opening_around_uncached_message_id_without_seq_falls_back_to_latest_and_locates_after_sync()
{
    let h = Harness::new(Setup {
        page_size: 40,
        max_seq: 10,
        visible_after_seq: 0,
        server: &[[1, 11]],
        local: &[[1, 10]],
        coverage: &[[1, 10]],
    })
    .await;
    let stores = h.stores.clone();
    *h.server.foreground.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            stores.messages.save_batch(&[row(11)]).await?;
            stores
                .timeline_coverage
                .add(CONVERSATION, SeqRange::new(11, 11).unwrap())
                .await?;
            Ok(())
        })
    }));

    // B-01: tapping a push notification before sync completes may only carry messageId without seq.
    // Must not fail with sdk.view.anchor_not_found; open latest gracefully and locate after sync.
    h.open_around(Some("s11"), None)
        .await
        .expect("uncached messageId without seq must not abort opening");
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if h.state().await.anchor_key.as_deref() == Some("server:s11") {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("foreground sync resolves pending anchor");
    let (window, _) = h.window().await;
    assert!(window.contains(&11));
}
