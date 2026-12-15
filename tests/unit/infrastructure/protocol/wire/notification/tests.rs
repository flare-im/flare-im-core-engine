use super::*;

/// 协议里未指明的取值按缺省，不认识的按最保守的一档。
#[test]
fn wire_settings_map_onto_the_dto() {
    let wire = WireSettings {
        quiet_hours: None,
        preview: 0,
        multi_device: 0,
        settings_version: 0,
        ..Default::default()
    };
    assert_eq!(
        UserNotificationSettings::from(&wire),
        UserNotificationSettings::default()
    );
    let odd = WireSettings {
        preview: 99,
        multi_device: 99,
        ..wire
    };
    let settings = UserNotificationSettings::from(&odd);
    assert_eq!(settings.preview, NotificationPreview::Hidden);
    assert_eq!(settings.multi_device, MultiDeviceAlertPolicy::Delay);
}

/// 部分更新：没带的项在协议里也不带，清除勿扰时段单独一个开关。
#[test]
fn an_update_carries_only_what_changes() {
    let request: UpdateUserNotificationSettingsRequest =
        serde_json::from_value(serde_json::json!({"preview": "hidden", "baseSettingsVersion": 4}))
            .unwrap();
    let wire = UserNotificationSettingsSync::from(&request);
    assert_eq!(wire.preview, Some(WirePreview::Hidden as i32));
    assert_eq!(wire.multi_device, None);
    assert_eq!(wire.quiet_hours, None);
    assert!(!wire.clear_quiet_hours);
    assert_eq!(wire.base_settings_version, 4);
}

#[test]
fn switches_round_trip_false_and_preserve_absent_fields() {
    let settings = UserNotificationSettings::from(&WireSettings {
        foreground_alerts: Some(false),
        sound: Some(false),
        vibration: None,
        ..Default::default()
    });
    assert!(!settings.foreground_alerts && !settings.sound && settings.vibration);
    let request: UpdateUserNotificationSettingsRequest =
        serde_json::from_str(r#"{"foregroundAlerts":true,"vibration":false}"#).unwrap();
    let wire = UserNotificationSettingsSync::from(&request);
    assert_eq!(wire.foreground_alerts, Some(true));
    assert_eq!(wire.sound, None);
    assert_eq!(wire.vibration, Some(false));
    assert!(
        serde_json::from_str::<UpdateUserNotificationSettingsRequest>(r#"{"sound":"0"}"#).is_err()
    );
}
