use std::collections::BTreeMap;

use super::{local_storage_scope, web_storage_deployment};
use crate::domain::config::CoreEndpoints;

#[test]
fn local_storage_partition_separates_namespace_app_and_user() {
    let a = local_storage_scope("core", "app-a", "same-user");
    assert_ne!(a, local_storage_scope("core", "app-b", "same-user"));
    assert_ne!(a, local_storage_scope("example", "app-a", "same-user"));
    assert_ne!(a, local_storage_scope("core", "app-a", "other-user"));
    assert_ne!(
        local_storage_scope("a:b", "c", "u"),
        local_storage_scope("a", "b:c", "u")
    );
    assert_ne!(
        local_storage_scope("core", "a/b", "u"),
        local_storage_scope("core", "a_b", "u")
    );
    assert_eq!(a, local_storage_scope(" core ", "app-a", " same-user "));
    assert_eq!(
        local_storage_scope("core", "default", "u"),
        local_storage_scope("core", "0", "u")
    );
}

#[test]
fn web_deployments_include_initial_transport_and_effective_service_routes() {
    let initial = CoreEndpoints {
        base_url: "https://fixture.example/core".into(),
        websocket_url: "wss://fixture.example/ws-a".into(),
        quic_url: None,
        media_base_url: None,
        service_base_urls: BTreeMap::from([(
            "business".into(),
            "https://fixture.example/a".into(),
        )]),
    }
    .validate(false)
    .unwrap();
    let same = CoreEndpoints {
        base_url: "https://fixture.example/core/".into(),
        media_base_url: Some("https://fixture.example/core".into()),
        ..initial.clone()
    }
    .validate(false)
    .unwrap();
    let no_registered_routes = BTreeMap::new();
    let deployment = web_storage_deployment(&initial, &no_registered_routes);
    assert_eq!(
        deployment,
        web_storage_deployment(&same, &no_registered_routes)
    );

    let other_transport = CoreEndpoints {
        websocket_url: "wss://fixture.example/ws-b".into(),
        ..initial.clone()
    };
    assert_ne!(
        deployment,
        web_storage_deployment(&other_transport, &no_registered_routes)
    );

    let registered = BTreeMap::from([("business".into(), "https://fixture.example/b".into())]);
    let configured = CoreEndpoints {
        service_base_urls: registered.clone(),
        ..initial.clone()
    };
    let fixed = web_storage_deployment(&initial, &registered);
    assert_ne!(deployment, fixed);
    assert_eq!(
        web_storage_deployment(&configured, &no_registered_routes),
        fixed
    );
}
