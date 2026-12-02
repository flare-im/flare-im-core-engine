use super::*;

pub(super) async fn verify_offline_anchor_reconnect() {
    use flare_im_core_engine::model::TimelineAnchor;

    init_tracing();
    let case = "r13";
    let (a, b) = (format!("r13a-{}", run_id()), format!("r13b-{}", run_id()));
    let (_, app) = phone(case, &b).await;
    let sender = online(case, &a, &format!("pc-{}", run_id()), SECONDARY).await;
    let conversation = single_chat(&sender, &b).await;
    send(&sender, &conversation, "before disconnect", &[]).await;
    app.switch.close().await;
    for i in 0..6 {
        send(&sender, &conversation, &format!("history {i}"), &[]).await;
    }
    let target = send(&sender, &conversation, "target", &[]).await;
    let (server_id, seq) = persisted(&target).await;
    for i in 0..6 {
        send(&sender, &conversation, &format!("later {i}"), &[]).await;
    }

    let mut updates = app
        .client
        .subscribe_event_type(SdkEventType::View(ViewEventType::Updated))
        .expect("subscribe before opening");
    let views = app.client.view().expect("view API");
    let opened = tokio::time::timeout(
        Duration::from_secs(2),
        views.open_timeline(OpenTimelineViewRequest {
            conversation_id: conversation,
            message_limit: 4,
            anchor: Some(TimelineAnchor {
                message_id: Some(server_id.clone()),
                seq: Some(seq),
            }),
        }),
    )
    .await
    .expect("first screen only reads local data")
    .expect("open anchored timeline");
    let mut view = TimelineViewState::default();
    view.open(&opened).expect("apply initial snapshot");
    assert!(view.anchor_key.is_none());
    assert!(view.rows.iter().all(|row| row.conversation_seq != seq));

    app.switch.reopen();
    app.client.reconnect_now().await.expect("reconnect");
    wait_phase(
        &app.client,
        ConnectionPhase::Online,
        Duration::from_secs(60),
    )
    .await;

    tokio::time::timeout(Duration::from_secs(15), async {
        while view.anchor_key.is_none() {
            let SdkEvent::View(update) = updates.recv().await.expect("anchored view update") else {
                panic!("unexpected view subscription event");
            };
            assert_eq!(update.view_id, opened.view_id);
            assert_eq!(view.receive(&update), Some(TimelineApply::Applied));
        }
    })
    .await
    .expect("reconnect resolves the anchor without reopening");
    let row = view
        .rows
        .iter()
        .find(|row| row.conversation_seq == seq)
        .expect("target row");
    assert_eq!(row.server_id, server_id);
    assert_eq!(view.anchor_key.as_deref(), Some(row.row_key().as_str()));
    assert!(!view.attached_to_latest);
    evidence(
        case,
        json!({ "viewId": opened.view_id, "anchorSeq": seq, "anchorKey": view.anchor_key }),
    );
}

pub(super) async fn verify_foreground_catch_up() {
    init_tracing();
    let case = "r12";
    let (a, b) = (format!("r12a-{}", run_id()), format!("r12b-{}", run_id()));
    let (_, app) = phone(case, &b).await;
    let sender = online(case, &a, &format!("pc-{}", run_id()), SECONDARY).await;
    let conversation = single_chat(&sender, &b).await;
    send(&sender, &conversation, "r12 before", &[]).await;
    app.switch.close().await;
    let mut last = String::new();
    for i in 0..40 {
        last = send(&sender, &conversation, &format!("r12 while away {i}"), &[]).await;
    }
    let (_, last_seq) = persisted(&last).await;
    let mut view_events = app
        .client
        .subscribe_event_type(SdkEventType::View(ViewEventType::Updated))
        .expect("subscribe before reconnect");
    let view_api = app.client.view().expect("message view API");
    let opened = tokio::time::timeout(
        Duration::from_secs(2),
        view_api.open_timeline(OpenTimelineViewRequest {
            conversation_id: conversation.clone(),
            message_limit: 50,
            anchor: None,
        }),
    )
    .await
    .expect("opening the view offline reads locally")
    .expect("open receiver timeline");
    let mut view = TimelineViewState::default();
    view.open(&opened).expect("apply the local snapshot");
    assert!(
        view.rows
            .iter()
            .all(|message| message.conversation_seq < last_seq)
    );

    app.switch.reopen();
    app.client.reconnect_now().await.expect("reconnect");
    wait_phase(
        &app.client,
        ConnectionPhase::Online,
        Duration::from_secs(60),
    )
    .await;

    let api = app.client.message().expect("message api");
    let started = Instant::now();
    let seqs = loop {
        let messages = api
            .list(&conversation, 0, 200)
            .await
            .expect("local messages")
            .value;
        let mut seqs: Vec<u64> = messages
            .iter()
            .map(|m| m.conversation_seq)
            .filter(|s| *s > 0)
            .collect();
        seqs.sort_unstable();
        seqs.dedup();
        if seqs.last() == Some(&last_seq) || started.elapsed() > Duration::from_secs(30) {
            break seqs;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    let gaps: Vec<(u64, u64)> = seqs
        .windows(2)
        .filter(|w| w[1] != w[0] + 1)
        .map(|w| (w[0], w[1]))
        .collect();

    evidence(
        case,
        json!({ "localSeqs": seqs.len(), "lastSeq": last_seq, "gaps": gaps }),
    );
    assert_eq!(seqs.last(), Some(&last_seq), "not caught up");
    assert!(gaps.is_empty(), "gaps in local history: {gaps:?}");

    let freshness = verify_local_read_checkpoint(&app.client, &conversation, last_seq).await;
    let view_freshness = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(checkpoint) = view.freshness
                && checkpoint.local_version == Some(last_seq)
            {
                return checkpoint;
            }
            let SdkEvent::View(update) = view_events.recv().await.expect("receiver view update")
            else {
                panic!("view subscription emitted a different event type");
            };
            assert_ne!(view.receive(&update), Some(TimelineApply::SnapshotRequired));
        }
    })
    .await
    .expect("the open view receives the committed sync checkpoint");
    assert!(view_freshness.first_sync_complete);
    assert!(view.rows.iter().any(|row| row.conversation_seq == last_seq));
    evidence(
        case,
        json!({ "freshness": freshness, "viewFreshness": view_freshness, "lastSeq": last_seq }),
    );
}

async fn verify_local_read_checkpoint(
    client: &IMClient,
    conversation: &str,
    last_seq: u64,
) -> flare_im_core_engine::model::TimelineFreshness {
    let api = client.conversation().expect("conversation api");
    let freshness = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let snapshot = api
                .open_timeline(
                    flare_im_core_engine::model::OpenConversationTimelineRequest {
                        conversation_id: conversation.to_owned(),
                        message_limit: 20,
                    },
                )
                .await
                .expect("read timeline snapshot");
            if snapshot
                .freshness
                .local_version
                .is_some_and(|seq| seq >= last_seq)
            {
                assert!(snapshot.freshness.first_sync_complete);
                assert!(
                    snapshot
                        .freshness
                        .last_synced_at
                        .is_some_and(|time| time > 0)
                );
                break snapshot.freshness;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    })
    .await
    .expect("catch-up publishes an authoritative freshness checkpoint");
    let messages = client.message().expect("message api");
    let list = messages
        .list(conversation, 0, 20)
        .await
        .expect("read ordinary message list");
    assert_eq!(list.freshness.local_version, freshness.local_version);
    assert_eq!(
        list.value.first().map(|row| row.conversation_seq),
        Some(last_seq)
    );
    let search = messages
        .search_by_query(MessageSearchQuery::in_conversation(
            conversation,
            "while away 39",
            20,
        ))
        .await
        .expect("search after catch-up");
    assert_eq!(search.freshness, list.freshness);
    assert_eq!(search.value.len(), 1);
    assert_eq!(search.value[0].conversation_seq, last_seq);
    freshness
}
