use super::*;
use crate::IMClient;

/// 焦点与后台展示方在登录前就能报，记在客户端；设置要等登录。
#[tokio::test]
async fn focus_and_presenter_work_before_login() {
    let client = IMClient::new();
    client.set_notification_focus(Some(" conv-1 ".to_string()));
    assert_eq!(
        client.runtime.device.notification_host.focus().as_deref(),
        Some("conv-1")
    );
    client.set_notification_focus(Some("   ".to_string()));
    assert_eq!(client.runtime.device.notification_host.focus(), None);

    client.set_background_presenter(true).await.unwrap();
    assert!(
        client
            .runtime
            .device
            .notification_host
            .background_presenter()
    );

    assert!(client.notification_settings().await.is_err());
    assert!(
        client
            .update_notification_settings(UpdateUserNotificationSettingsRequest::default())
            .await
            .is_err()
    );
}

/// 共用目录登录前就能报，只收绝对路径，`None` 清掉；没有会话时后台刷新照常答复、没有完成。
#[tokio::test]
async fn the_snapshot_directory_and_background_refresh_work_without_a_session() {
    let client = IMClient::new();
    let directory = std::env::temp_dir().join("flare-notify");
    client
        .set_notification_snapshot_directory(Some(directory.display().to_string()))
        .await
        .unwrap();
    assert_eq!(
        client
            .runtime
            .device
            .notification_host
            .snapshot_directory()
            .as_deref(),
        Some(directory.as_path())
    );
    assert!(
        client
            .set_notification_snapshot_directory(Some("relative/dir".into()))
            .await
            .is_err()
    );
    client
        .set_notification_snapshot_directory(Some("  ".into()))
        .await
        .unwrap();
    assert_eq!(
        client.runtime.device.notification_host.snapshot_directory(),
        None
    );

    let refreshed = client.background_refresh(25_000).await.unwrap();
    assert!(!refreshed.completed);
}
