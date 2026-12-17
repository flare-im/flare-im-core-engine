use super::*;

async fn catch_up(harness: &Harness, messages: Vec<IMMessage>) {
    let candidates = harness.center.catch_up_candidates(&messages, "me");
    harness.center.present_catch_up(candidates, "me").await;
}

async fn save(harness: &Harness, conversation: Conversation) {
    harness
        .stores
        .conversations
        .save_one(&conversation)
        .await
        .unwrap();
}

/// 后台、提醒不归推送：断线期间同一会话到的五条合成一条系统通知，带条数，正文是最新一条，响一次。
#[tokio::test]
async fn background_without_push_coalesces_a_conversation_into_one_loud_alert() {
    let mut h = harness(Some(AlertSurface::System));
    save(&h, group("g1", "项目群")).await;
    catch_up(
        &h,
        (1..=5)
            .map(|seq| text("g1", seq, "ann", &format!("第{seq}条")))
            .collect(),
    )
    .await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1, "{presented:?}");
    let alert = &presented[0];
    assert_eq!(alert.count, 5);
    assert_eq!(alert.seq, 5);
    assert_eq!(alert.surface, "system");
    assert_eq!(
        (alert.title.as_str(), alert.body.as_str()),
        ("[5条] 项目群", "ANN: 第5条")
    );
    assert!(alert.sound && alert.vibrate);
    // 记进台账：同一条的推送再到达时不响。
    assert_eq!(
        h.alerts.claim_alert(&alert.collapse_id, 5, false),
        Err(AlertSkip::AlreadyAlerted)
    );
}

/// 几个会话一起补回来：每个会话一条，整批只响一次。
#[tokio::test]
async fn a_catch_up_batch_rings_at_most_once() {
    let mut h = harness(Some(AlertSurface::System));
    save(&h, group("g1", "项目群")).await;
    save(&h, group("g2", "读书会")).await;
    catch_up(
        &h,
        vec![
            text("g1", 1, "ann", "a"),
            text("g2", 1, "bob", "b"),
            text("g1", 2, "ann", "c"),
            text("g2", 2, "bob", "d"),
        ],
    )
    .await;
    let (presented, _) = drain(&mut h.events);
    let per_conversation: Vec<_> = presented
        .iter()
        .map(|p| (p.conversation_id.as_str(), p.count))
        .collect();
    assert_eq!(per_conversation, [("g1", 2), ("g2", 2)]);
    assert_eq!(presented.iter().filter(|p| p.sound).count(), 1);
}

/// 提醒归推送（推送会补）、在前台、提示归推送通道（手机没有后台展示方）：都不补提醒。
#[tokio::test]
async fn push_foreground_or_no_presenter_adds_no_catch_up_alert() {
    for (surface, push) in [
        (Some(AlertSurface::System), true),
        (Some(AlertSurface::InApp), false),
        (None, false),
    ] {
        let mut h = harness(surface);
        h.reach.set_push(push);
        save(&h, group("g1", "项目群")).await;
        catch_up(&h, vec![text("g1", 1, "ann", "a")]).await;
        let (presented, _) = drain(&mut h.events);
        assert!(
            presented.is_empty(),
            "{surface:?} push={push}: {presented:?}"
        );
    }
}

/// 已读到的、自己发的、撤回的、台账里提示过的都不补；剩下的照常提醒。
#[tokio::test]
async fn read_own_recalled_and_already_alerted_messages_are_skipped() {
    let mut h = harness(Some(AlertSurface::System));
    save(
        &h,
        Conversation {
            last_read_seq: 2,
            ..group("g1", "项目群")
        },
    )
    .await;
    let collapse_id = h.alerts.collapse_id("g1").unwrap();
    h.alerts.claim_alert(&collapse_id, 5, false).unwrap();
    let mut recalled = text("g1", 4, "ann", "撤回了");
    recalled.is_recalled = true;
    catch_up(
        &h,
        vec![
            text("g1", 1, "ann", "读过"),
            text("g1", 2, "ann", "读过"),
            text("g1", 3, "me", "我发的"),
            recalled,
            text("g1", 5, "ann", "提示过"),
        ],
    )
    .await;
    assert!(drain(&mut h.events).0.is_empty());

    catch_up(&h, vec![text("g1", 6, "ann", "新的")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1);
    assert_eq!((presented[0].seq, presented[0].count), (6, 1));
}

/// 触达诊断的统计：补拉出的系统通知记下时刻、补提醒加一；应用内横幅两样都不改。
#[tokio::test]
async fn system_and_catch_up_alerts_are_counted_in_app_banners_are_not() {
    let mut h = harness(Some(AlertSurface::System));
    let host = Arc::new(NotificationHost::default());
    h.center.adopt_host(host.clone());
    save(&h, group("g1", "项目群")).await;
    catch_up(&h, (1..=3).map(|seq| text("g1", seq, "ann", "x")).collect()).await;
    assert_eq!(drain(&mut h.events).0.len(), 1);
    let (last_alert, last_remote_push, catch_ups) = host.alert_stats();
    assert!(last_alert.is_some());
    assert_eq!((last_remote_push, catch_ups), (None, 1));

    let mut h = harness(Some(AlertSurface::InApp));
    let host = Arc::new(NotificationHost::default());
    h.center.adopt_host(host.clone());
    save(&h, group("g1", "项目群")).await;
    deliver(&h, vec![text("g1", 1, "ann", "前台")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1);
    assert_eq!(presented[0].surface, "inApp");
    assert_eq!(host.alert_stats(), (None, None, 0));
}
