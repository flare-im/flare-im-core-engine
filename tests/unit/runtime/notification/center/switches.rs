use super::*;

#[tokio::test]
async fn sound_and_vibration_are_independent_for_foreground_and_background() {
    for foreground in [true, false] {
        for (sound, vibration) in [(false, true), (true, false), (false, false), (true, true)] {
            let mut h = harness(true);
            h.reach.set_foreground(foreground);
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
    let mut h = harness_foreground();
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    let mut push = drain(&mut h.events).0.remove(0);
    h.center.bind_settings_scope("app", "alice");
    h.center
        .commit_settings(UserNotificationSettings {
            vibration: false,
            ..Default::default()
        })
        .await;
    let mut cold = harness_with_stores(true, h.stores.clone());
    cold.center.bind_settings_scope("app", "alice");
    assert!(cold.center.route_remote_presentation(&mut push).await);
    assert!(push.sound && !push.vibrate);
    assert!(
        drain(&mut cold.events).0.is_empty(),
        "remote system pushes are shown by the platform adapter, not re-emitted on the event bus"
    );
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

/// R6：冷启动读不到设置时，非聚焦系统通知照载荷的响铃与振动展示（服务端按用户设置定的），
/// 不降成静音，也不替载荷打开它关掉的效果；但当前聚焦会话仍静默抑制。
#[tokio::test]
async fn a_stalled_projection_keeps_the_push_effects_and_respects_focus() {
    let mut h = harness_foreground();
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    let mut push = drain(&mut h.events).0.remove(0);
    let _blocked = h.center.settings_io.lock().await;
    assert!(push.sound && push.vibrate);
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(
        push.sound && push.vibrate,
        "R6: a settings timeout muted the push"
    );
    push.vibrate = false;
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(push.sound && !push.vibrate);

    let host = Arc::new(NotificationHost::default());
    host.set_focus(Some("c".into()));
    h.center.adopt_host(host);
    assert!(!h.center.route_remote_presentation(&mut push).await);
}

#[tokio::test]
async fn a_remote_presentation_obeys_the_current_focus_and_does_not_restore_disabled_effects() {
    let mut h = harness_foreground();
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    let mut push = drain(&mut h.events).0.remove(0);
    let host = Arc::new(NotificationHost::default());
    h.center.adopt_host(host.clone());
    host.set_focus(Some("c".into()));
    assert!(!h.center.route_remote_presentation(&mut push).await);
    assert!(drain(&mut h.events).0.is_empty());
    host.set_focus(None);
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(
        drain(&mut h.events).0.is_empty(),
        "a system push is shown by its platform adapter"
    );
    h.center
        .commit_settings(UserNotificationSettings {
            sound: false,
            ..Default::default()
        })
        .await;
    push.vibrate = false;
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(!push.sound && !push.vibrate);
    assert!(
        drain(&mut h.events).0.is_empty(),
        "a system push is shown by its platform adapter"
    );
}

/// I1：本进程有意不响的（正在看、免打扰）也确认，所以记进台账，同一条的推送再来不响；
/// 提示归推送（后台没有展示方）时不确认，台账不记，推送照常提示。
#[tokio::test]
async fn silenced_live_messages_are_recorded_and_push_owned_ones_are_not() {
    let h = harness_foreground();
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

    h.reach.set(false);
    deliver(&h, vec![text("c", 6, "a", "后台没有展示方")]).await;
    assert_eq!(
        h.alerts
            .claim_alert(&h.alerts.collapse_id("c").unwrap(), 6, false),
        Ok(()),
        "push owns it: nothing recorded"
    );
}

/// 旧本地投影缓存里的 `foregroundAlerts` 键在恢复时被宽容忽略，其余设置项正常生效。
#[tokio::test]
async fn restored_cached_projection_ignores_retired_foreground_alerts_key() {
    let stores = in_memory_im_provider();
    let key = "notification_settings_projection:3:app:alice";
    let cached_json = r#"{"freshness":{"localVersion":4,"lastSyncedAt":1700000000000,"firstSyncComplete":true},"value":{"foregroundAlerts":false,"sound":false,"vibration":true,"preview":"senderOnly","multiDevice":"immediate","settingsVersion":4}}"#;
    stores
        .store_ports()
        .cursors
        .save_raw(key, cached_json)
        .await
        .unwrap();

    let h = harness_with_stores(true, stores);
    h.center.bind_settings_scope("app", "alice");
    let read = h.center.settings().await.unwrap();
    assert_eq!(
        read.value,
        Some(UserNotificationSettings {
            sound: false,
            vibration: true,
            quiet_hours: None,
            preview: NotificationPreview::SenderOnly,
            multi_device: MultiDeviceAlertPolicy::Immediate,
            settings_version: 4,
        })
    );
}
