use super::*;

#[test]
fn switches_are_enabled_by_default_and_each_saves_a_single_versioned_patch() {
    let base = stored(None);
    for field in ["foregroundAlerts", "sound", "vibration"] {
        let mut value = serde_json::to_value(alert_preferences_of(&base, None)).unwrap();
        assert_eq!(value[field], true, "{field}");
        value[field] = false.into();
        let next = serde_json::from_value(value).unwrap();
        let change = alert_update_of(&base, &next).unwrap();
        assert_eq!(
            serde_json::to_value(change).unwrap(),
            serde_json::json!({(field): false, "baseSettingsVersion": 7, "clearQuietHours": false})
        );
    }
}

fn stored(quiet_hours: Option<QuietHours>) -> UserNotificationSettings {
    UserNotificationSettings {
        quiet_hours,
        settings_version: 7,
        ..Default::default()
    }
}

#[test]
fn quiet_hours_turned_off_keep_the_times_shown() {
    let mut shown = NotificationAlertPreferences::default();
    shown.quiet_hours.start_minute = 60;
    let value = alert_preferences_of(&stored(None), Some(&shown));
    assert!(!value.quiet_hours.enabled);
    assert_eq!(value.quiet_hours.start_minute, 60);
}

#[test]
fn the_update_carries_only_what_changed_on_the_stored_version() {
    let base = stored(Some(QuietHours {
        start_minute: 1320,
        end_minute: 480,
        weekdays: 0,
        allow_mentions: true,
    }));
    let mut next = alert_preferences_of(&base, None);
    assert_eq!(alert_update_of(&base, &next), None);
    next.preview = NotificationPreview::Hidden;
    let update = alert_update_of(&base, &next).expect("preview changed");
    assert_eq!(update.base_settings_version, 7);
    assert_eq!(update.preview, Some(NotificationPreview::Hidden));
    assert!(update.quiet_hours.is_none() && !update.clear_quiet_hours);
    next.quiet_hours.enabled = false;
    assert!(alert_update_of(&base, &next).unwrap().clear_quiet_hours);
}
