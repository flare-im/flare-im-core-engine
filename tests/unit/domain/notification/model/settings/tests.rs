use super::*;

/// 线上 JSON 是驼峰；没设置的可选项不出现。
#[test]
fn settings_use_camel_case_on_the_wire() {
    let settings = UserNotificationSettings {
        quiet_hours: Some(QuietHours {
            start_minute: 1_320,
            end_minute: 420,
            weekdays: 0,
            allow_mentions: true,
        }),
        preview: NotificationPreview::SenderOnly,
        multi_device: MultiDeviceAlertPolicy::BadgeOnly,
        settings_version: 3,
        foreground_alerts: false,
        sound: true,
        vibration: false,
    };
    assert_eq!(
        serde_json::to_value(&settings).unwrap(),
        serde_json::json!({
            "quietHours": {"startMinute": 1320, "endMinute": 420, "weekdays": 0, "allowMentions": true},
            "preview": "senderOnly",
            "multiDevice": "badgeOnly",
            "settingsVersion": 3,
            "foregroundAlerts": false, "sound": true, "vibration": false
        })
    );
    assert_eq!(
        serde_json::to_value(UserNotificationSettings::default()).unwrap(),
        serde_json::json!({"preview": "full", "multiDevice": "delay", "settingsVersion": 0,
            "foregroundAlerts": true, "sound": true, "vibration": true})
    );
    let stored: UserNotificationSettings = serde_json::from_str(r#"{"preview":"full"}"#).unwrap();
    assert_eq!(stored, UserNotificationSettings::default());
}

/// 撤掉与角标两个事件的载荷是驼峰的固定形状。
#[test]
fn event_payloads_use_camel_case_on_the_wire() {
    let clear = NotificationClearEvent {
        collapse_ids: vec!["c:1".into()],
        all: false,
    };
    assert_eq!(
        serde_json::to_value(&clear).unwrap(),
        serde_json::json!({"collapseIds": ["c:1"], "all": false})
    );
    assert_eq!(
        serde_json::to_value(NotificationBadgeEvent { count: 3 }).unwrap(),
        serde_json::json!({"count": 3})
    );
}

/// 快照目录与后台刷新：驼峰键，没给目录时键不出现，认不得的键拒绝。
#[test]
fn snapshot_directory_and_background_refresh_use_camel_case() {
    let request: SetNotificationSnapshotDirectoryRequest =
        serde_json::from_value(serde_json::json!({"directory": "/group/flare-notify"})).unwrap();
    assert_eq!(request.directory.as_deref(), Some("/group/flare-notify"));
    assert_eq!(
        serde_json::to_value(SetNotificationSnapshotDirectoryRequest::default()).unwrap(),
        serde_json::json!({})
    );
    let refresh: BackgroundRefreshRequest =
        serde_json::from_value(serde_json::json!({"budgetMs": 25000})).unwrap();
    assert_eq!(refresh.budget_ms, 25_000);
    assert!(
        serde_json::from_value::<BackgroundRefreshRequest>(serde_json::json!({"budget": 1}))
            .is_err()
    );
    assert_eq!(
        serde_json::to_value(BackgroundRefreshResult { completed: true }).unwrap(),
        serde_json::json!({"completed": true})
    );
}

/// 部分更新至少改一项，认不得的键拒绝。
#[test]
fn an_update_must_change_something_known() {
    let request: UpdateUserNotificationSettingsRequest =
        serde_json::from_value(serde_json::json!({"preview": "hidden", "baseSettingsVersion": 4}))
            .unwrap();
    assert!(request.changes_something());
    assert!(!UpdateUserNotificationSettingsRequest::default().changes_something());
    assert!(
        serde_json::from_value::<UpdateUserNotificationSettingsRequest>(
            serde_json::json!({"previewMode": "hidden"})
        )
        .is_err(),
        "认不得的键拒绝"
    );
}
