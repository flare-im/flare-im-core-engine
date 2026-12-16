use super::*;

#[tokio::test]
async fn foreground_switch_suppresses_only_in_app_presentations() {
    let mut h = harness(Some(AlertSurface::InApp));
    h.center
        .commit_settings(UserNotificationSettings {
            foreground_alerts: false,
            ..Default::default()
        })
        .await;
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    assert!(drain(&mut h.events).0.is_empty());
    h.reach.set(Some(AlertSurface::System));
    deliver(&h, vec![text("c", 2, "a", "second")]).await;
    assert_eq!(drain(&mut h.events).0[0].surface, "system");
}

#[tokio::test]
async fn sound_and_vibration_are_independent_on_both_surfaces() {
    for surface in [AlertSurface::InApp, AlertSurface::System] {
        for (sound, vibration) in [(false, true), (true, false), (false, false), (true, true)] {
            let mut h = harness(Some(surface));
            h.center
                .commit_settings(UserNotificationSettings {
                    sound,
                    vibration,
                    ..Default::default()
                })
                .await;
            deliver(&h, vec![text("c", 1, "a", "first")]).await;
            let (shown, _) = drain(&mut h.events);
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].channel, "messages");
            assert_eq!(shown[0].sound, sound);
            assert_eq!(shown[0].vibrate, vibration);
        }
    }
}

#[tokio::test]
async fn a_push_arriving_before_account_restore_obeys_stored_switches() {
    let mut h = harness(Some(AlertSurface::InApp));
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    let mut push = drain(&mut h.events).0.remove(0);
    h.center.bind_settings_scope("app", "alice");
    h.center
        .commit_settings(UserNotificationSettings {
            foreground_alerts: false,
            vibration: false,
            ..Default::default()
        })
        .await;
    let mut cold = harness_with_stores(Some(AlertSurface::InApp), h.stores.clone());
    cold.center.bind_settings_scope("app", "alice");
    assert!(!cold.center.route_remote_presentation(&mut push).await);
    assert!(drain(&mut cold.events).0.is_empty());
    push.surface = "system".into();
    assert!(cold.center.route_remote_presentation(&mut push).await);
    assert!(push.sound && !push.vibrate);
}

#[test]
fn a_silent_refresh_has_no_popup_even_for_a_priority_message() {
    let mut candidate = Candidate {
        message: text("c", 1, "a", "first"),
        tier: Tier::Priority,
        mentioned: true,
        urgent: false,
        kind: ConversationKind::Group,
    };
    assert_eq!(channel(&candidate, true), "mentions");
    assert_eq!(channel(&candidate, false), "quiet");
    candidate.urgent = true;
    assert_eq!(channel(&candidate, true), "urgent");
    assert_eq!(channel(&candidate, false), "quiet");
}

/// R6：冷启动读不到设置时不出前台横幅；系统通知照载荷的响铃与振动展示（服务端按用户设置定的），
/// 不降成静音，也不替载荷打开它关掉的效果。
#[tokio::test]
async fn a_stalled_projection_shows_no_foreground_banner_and_keeps_the_push_effects() {
    let mut h = harness(Some(AlertSurface::InApp));
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    let mut push = drain(&mut h.events).0.remove(0);
    let _blocked = h.center.settings_io.lock().await;
    assert!(!h.center.route_remote_presentation(&mut push).await);
    assert!(drain(&mut h.events).0.is_empty());
    push.surface = "system".into();
    assert!(push.sound && push.vibrate);
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(
        push.sound && push.vibrate,
        "R6: a settings timeout muted the push"
    );
    push.vibrate = false;
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(push.sound && !push.vibrate);
}

#[tokio::test]
async fn a_remote_presentation_obeys_the_current_focus_and_does_not_restore_disabled_effects() {
    let mut h = harness(Some(AlertSurface::InApp));
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    let mut push = drain(&mut h.events).0.remove(0);
    let host = Arc::new(NotificationHost::default());
    h.center.adopt_host(host.clone());
    host.set_focus(Some("c".into()));
    assert!(!h.center.route_remote_presentation(&mut push).await);
    assert!(drain(&mut h.events).0.is_empty());
    host.set_focus(None);
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert_eq!(
        drain(&mut h.events).0,
        vec![push.clone()],
        "the host needs one in-app event for a foreground push"
    );
    h.center
        .commit_settings(UserNotificationSettings {
            foreground_alerts: false,
            sound: false,
            ..Default::default()
        })
        .await;
    assert!(!h.center.route_remote_presentation(&mut push).await);
    push.surface = "system".into();
    push.vibrate = false;
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(!push.sound && !push.vibrate);
    assert!(
        drain(&mut h.events).0.is_empty(),
        "a system push is shown by its platform adapter"
    );
}

/// I1：本进程有意不响的（正在看、关了前台提醒、免打扰）也确认，所以记进台账，同一条的推送再来
/// 不响；提示归推送（后台没有展示方）时不确认，台账不记，推送照常提示。
#[tokio::test]
async fn silenced_live_messages_are_recorded_and_push_owned_ones_are_not() {
    let h = harness(Some(AlertSurface::InApp));
    let mut muted = group("muted", "免打扰群");
    muted.is_muted = true;
    h.stores.conversations.save_one(&muted).await.unwrap();
    let host = Arc::new(NotificationHost::default());
    host.set_focus(Some("open".into()));
    h.center.adopt_host(host);
    deliver(
        &h,
        vec![
            text("open", 3, "a", "正在看"),
            text("muted", 4, "a", "免打扰"),
        ],
    )
    .await;
    for (conversation, seq) in [("open", 3), ("muted", 4)] {
        assert_eq!(
            h.alerts
                .claim_alert(&h.alerts.collapse_id(conversation).unwrap(), seq, false),
            Err(AlertSkip::AlreadyAlerted),
            "{conversation}"
        );
    }

    h.center
        .commit_settings(UserNotificationSettings {
            foreground_alerts: false,
            ..Default::default()
        })
        .await;
    deliver(&h, vec![text("c", 5, "a", "前台提醒关了")]).await;
    assert_eq!(
        h.alerts
            .claim_alert(&h.alerts.collapse_id("c").unwrap(), 5, false),
        Err(AlertSkip::AlreadyAlerted)
    );

    h.reach.set(None);
    deliver(&h, vec![text("c", 6, "a", "后台没有展示方")]).await;
    assert_eq!(
        h.alerts
            .claim_alert(&h.alerts.collapse_id("c").unwrap(), 6, false),
        Ok(()),
        "push owns it: nothing recorded"
    );
}
