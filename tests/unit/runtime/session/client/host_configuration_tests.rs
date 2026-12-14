use super::{IMClient, SdkConfigOverlay, fixture_endpoints};

async fn assert_endpoint_origin(
    name: &str,
    environment: &str,
    selected_development: Option<bool>,
    expected_badge: bool,
    expected_cleartext: bool,
) {
    use crate::extension::storage::LoginDbKind;
    use crate::runtime::assembler::account_config::merge_sdk_config;

    let root = super::fresh_data_root(name);
    let config = SdkConfigOverlay {
        data_url: Some(root.display().to_string()),
        endpoints: Some(fixture_endpoints()),
        endpoint_development_mode: selected_development,
        ..Default::default()
    };
    let client = IMClient::builder()
        .environment(Some(environment.into()))
        .config(merge_sdk_config(Some(&config)))
        .stores(super::in_memory_empty_im_provider())
        .build()
        .unwrap();
    assert_eq!(
        client.connection_status().await.development_mode,
        expected_badge
    );

    // The host passes its selected group through JSON to the client's init operation.
    let wire = serde_json::to_value(&config).unwrap();
    assert_eq!(
        wire.get("endpointDevelopmentMode")
            .map(|v| v.as_bool().unwrap()),
        selected_development
    );
    client
        .init(None, Some(serde_json::from_value(wire).unwrap()))
        .await
        .unwrap();
    let status = client.connection_status().await;
    assert_eq!(
        serde_json::to_value(status).unwrap()["developmentMode"],
        expected_badge
    );
    assert_cleartext_policy(&client, expected_cleartext).await;

    client
        .prepare(
            "alice",
            LoginDbKind::provided(crate::storage::in_memory_im_provider()),
        )
        .await
        .unwrap();
    assert_eq!(
        client.connection_status().await.development_mode,
        expected_badge
    );
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

async fn assert_cleartext_policy(client: &IMClient, allowed: bool) {
    let route = crate::domain::config::ServiceRoute {
        base_url: Some("http://fixture.example".into()),
        ..Default::default()
    };
    let http = client.service_http().await.unwrap();
    let result = http.register_route("fixture", route, None);
    if allowed {
        result.unwrap();
    } else {
        assert_eq!(
            result.unwrap_err().code(),
            Some(crate::error::ErrorCode::ConfigurationError)
        );
    }
}

#[tokio::test]
async fn direct_development_endpoints_report_development_mode() {
    assert_endpoint_origin("direct-dev", "dev", None, true, true).await;
}

#[tokio::test]
async fn managed_signed_endpoints_in_development_do_not_report_development_mode() {
    assert_endpoint_origin("managed-signed", "development", Some(false), false, true).await;
}

#[tokio::test]
async fn managed_development_endpoints_report_development_mode_without_enabling_cleartext() {
    assert_endpoint_origin("managed-dev", "production", Some(true), true, false).await;
}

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
