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

#[tokio::test]
async fn a_stalled_projection_never_enables_an_effect_or_a_foreground_banner() {
    let mut h = harness(Some(AlertSurface::InApp));
    deliver(&h, vec![text("c", 1, "a", "first")]).await;
    let mut push = drain(&mut h.events).0.remove(0);
    let _blocked = h.center.settings_io.lock().await;
    assert!(!h.center.route_remote_presentation(&mut push).await);
    assert!(drain(&mut h.events).0.is_empty());
    push.surface = "system".into();
    assert!(h.center.route_remote_presentation(&mut push).await);
    assert!(!push.sound && !push.vibrate);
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
