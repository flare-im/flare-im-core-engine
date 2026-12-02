use super::{IMClient, SdkConfigOverlay, fixture_endpoints};

#[tokio::test]
async fn uninit_clears_init_configuration() {
    let client = IMClient::new();
    let data_root =
        std::env::temp_dir().join(format!("flare-im-uninit-test-{}", std::process::id()));
    client
        .init(
            Some("dev".to_string()),
            Some(SdkConfigOverlay {
                data_url: Some(format!("file://{}", data_root.display())),
                endpoints: Some(fixture_endpoints()),
                ..SdkConfigOverlay::default()
            }),
        )
        .await
        .expect("init sdk");

    assert!(client.data_root().await.is_some());
    client.uninit().await.expect("uninit sdk");

    let (environment, sdk_config) = client.config_snapshot().await;
    assert!(environment.is_none());
    assert!(sdk_config.is_none());
    assert!(client.data_root().await.is_none());
    assert!(!client.session_active_sync());
    let _ = tokio::fs::remove_dir_all(data_root).await;
}

#[tokio::test]
async fn fixed_endpoints_initialize_direct_connection() {
    let client = IMClient::new();
    let data_root =
        std::env::temp_dir().join(format!("flare-im-fixed-test-{}", std::process::id()));
    let endpoints = crate::domain::config::CoreEndpoints {
        websocket_url: "wss://127.0.0.1:9/ws".into(),
        base_url: "https://127.0.0.1:9".into(),
        quic_url: None,
        media_base_url: None,
        service_base_urls: Default::default(),
    };
    client
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(format!("file://{}", data_root.display())),
                endpoints: Some(endpoints),
                ..Default::default()
            }),
        )
        .await
        .expect("init fixed endpoints");

    let status = client.connection_status().await;
    assert_eq!(status.endpoint_revision, Some(1));
    assert!(!status.development_mode);

    client.uninit().await.expect("uninit sdk");
    let _ = tokio::fs::remove_dir_all(data_root).await;
}

#[test]
fn host_can_initialize_and_prepare_a_subpath_without_entering_core_tokio() {
    let client = IMClient::new();
    let root = std::env::temp_dir().join(format!("flare-im-host-{}", uuid::Uuid::new_v4()));
    let nested = futures::executor::block_on(async {
        client
            .init(
                Some("dev".into()),
                Some(SdkConfigOverlay {
                    data_url: Some(format!("file://{}", root.display())),
                    endpoints: Some(fixture_endpoints()),
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        client
            .runtime
            .resolve_data_subpath("attachments/item")
            .await
            .unwrap()
    });
    assert_eq!(nested, root.join("attachments/item"));
    assert!(root.join("attachments").is_dir());
    std::fs::remove_dir_all(root).unwrap();
}
