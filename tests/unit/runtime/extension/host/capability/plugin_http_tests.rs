use super::*;
use crate::events::{EventBus, EventReceiver, PluginEvent, SdkEvent};
use std::time::Duration;

const COMMAND: &str = "example.poll.move";

async fn restore_request(events: &mut EventReceiver) -> u64 {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let SdkEvent::Plugin(PluginEvent::CapabilityRequest {
                request_id,
                method,
                request,
            }) = events.recv().await.unwrap()
            {
                assert_eq!(method, "restoreSession");
                assert_eq!(request, json!({"pluginId":PLUGIN,"userId":"u1"}));
                return request_id;
            }
        }
    })
    .await
    .unwrap()
}

async fn blocked_session(f: &mut Fixture, reason: &str) -> (String, EventReceiver) {
    f.context.set_auth_context("expired".to_owned(), None).await;
    f.context.ensure_identity("u1", "201").await;
    let bus = EventBus::new();
    let events = bus.subscribe();
    f.api.bus = Some(bus);
    let session = greeted(f).await;
    f.errors
        .lock()
        .unwrap()
        .insert(COMMAND.into(), (401, reason.into()));
    (session, events)
}

#[tokio::test]
async fn login_replays_waiting_commands_once_with_original_identity() {
    let (mut f, root) = fixture(&archive(16)).await;
    let (session, mut events) = blocked_session(&mut f, "TOKEN_EXPIRED").await;
    let bridge_call = |id: &str| {
        let api = f.api.clone();
        let session = session.clone();
        let envelope = http_request(id, "POST", "/move", json!({"task":"t1"}), Some(id));
        tokio::spawn(async move {
            api.plugin_bundle_bridge(json!({"sessionId":session,"envelope":envelope.to_string()}))
                .await
                .unwrap()
        })
    };
    let first = bridge_call("first");
    let second = bridge_call("second");
    let request = restore_request(&mut events).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.calls_to(COMMAND).len() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!first.is_finished() && !second.is_finished());
    assert_eq!(
        f.api.plugin_host.capability_host.requests.waiting().len(),
        1
    );
    f.errors.lock().unwrap().remove(COMMAND);
    f.context.set_auth_context("new-bearer".into(), None).await;
    assert!(
        f.api
            .plugin_host
            .capability_host
            .requests
            .complete(request, json!({"restored":true}))
    );
    for running in [first, second] {
        let reply = running.await.unwrap();
        assert_eq!(answer(&reply)["result"]["status"], 200);
    }
    let mut command_ids: Vec<_> = f
        .calls_to(COMMAND)
        .into_iter()
        .map(|call| call["payload"]["commandId"].as_str().unwrap().to_owned())
        .collect();
    command_ids.sort();
    assert_eq!(command_ids, ["first", "first", "second", "second"]);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn unanswered_login_timeout_and_cancel_do_not_replay() {
    for cancel in [false, true] {
        let (mut f, root) = fixture(&archive(16)).await;
        let (session, mut events) = blocked_session(&mut f, "TOKEN_REVOKED").await;
        let future = bridge(
            &f,
            &session,
            http_request("move", "POST", "/move", json!({}), Some("stable")),
            false,
        );
        tokio::pin!(future);
        tokio::select! {
            id = restore_request(&mut events) => {
                if cancel {
                    assert!(f.api.plugin_host.capability_host.requests.complete(id, json!({"cancelled":true})));
                } else {
                    tokio::time::pause();
                    tokio::time::advance(Duration::from_secs(121)).await;
                    tokio::time::resume();
                }
            }
            result = &mut future => panic!("request finished before login: {result}"),
        }
        let result = answer(&future.await);
        assert_eq!(result["error"]["code"], "unauthenticated");
        assert_eq!(result["error"]["status"], 401);
        assert_eq!(f.calls_to(COMMAND).len(), 1);
        assert!(
            f.api
                .plugin_host
                .capability_host
                .requests
                .waiting()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

#[tokio::test]
async fn declared_and_platform_errors_keep_their_codes_and_retryability() {
    let (f, root) = fixture(&archive(16)).await;
    let session = greeted(&f).await;
    f.api
        .plugin_host
        .bundles
        .sessions
        .with(&session, |session| session.set_locale("zh-CN"));
    for (index, (status, reason, expected, retryable)) in [
        (409, "example.poll.closed", "example.poll.closed", false),
        (
            429,
            "CAPABILITY_DISPATCH_RATE_LIMITED",
            "rate_limited",
            true,
        ),
        (403, "PLUGIN_PERMISSION_DENIED", "revoked", false),
        (504, "PROXY_TIMEOUT", "timeout", true),
    ]
    .into_iter()
    .enumerate()
    {
        f.errors
            .lock()
            .unwrap()
            .insert(COMMAND.into(), (status, reason.into()));
        let envelope = http_request(
            &format!("c{index}"),
            "POST",
            "/move",
            json!({}),
            Some("stable"),
        );
        let result = answer(&bridge(&f, &session, envelope, false).await);
        let error = &result["error"];
        assert_eq!(error["code"], expected);
        assert_eq!(error["status"], status);
        assert_eq!(error["retryable"], retryable);
        if status == 409 {
            assert_eq!(error["message"], "已关闭");
        }
    }
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn connection_failure_is_offline_without_asking_the_host_to_log_in() {
    let (mut f, root) = fixture(&archive(16)).await;
    let session = greeted(&f).await;
    f.api.http = Some(HttpClient::new("http://127.0.0.1:1"));
    let envelope = http_request("q", "GET", "/polls/a", json!({}), None);
    let result = answer(&bridge(&f, &session, envelope, false).await);
    assert_eq!(result["error"]["status"], 503);
    assert_eq!(result["error"]["code"], "offline");
    assert_eq!(result["error"]["retryable"], true);
    assert!(
        f.api
            .plugin_host
            .capability_host
            .requests
            .waiting()
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_shadowed_path_does_not_pick_an_operation() {
    let (f, root) = fixture(&archive(16)).await;
    let session = greeted(&f).await;
    f.api
        .plugin_host
        .bundles
        .sessions
        .with(&session, |session| {
            let operation = "example.poll.other".to_owned();
            session.grant.operations.insert(operation.clone());
            session.grant.http_routes.insert(
                operation,
                serde_json::from_value(json!({
                    "method":"GET","path":"/polls/featured","audience":"user"
                }))
                .unwrap(),
            );
        });
    let envelope = http_request("q", "GET", "/polls/featured", json!({}), None);
    let result = answer(&bridge(&f, &session, envelope, false).await);
    assert_eq!(result["error"]["status"], 404);
    assert!(f.calls_to("example.poll.get").is_empty());
    assert!(f.calls_to("example.poll.other").is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn conditional_catalog_refresh_renews_lease_and_replaces_same_version_authority() {
    let (f, root) = fixture(&archive(16)).await;
    let operation = flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION;
    let session = greeted(&f).await;
    assert_eq!(f.calls_to(operation)[0]["payload"]["digest"], Value::Null);
    let previous = f.catalog.lock().unwrap().clone();
    {
        let mut catalog = f.catalog.lock().unwrap();
        catalog["version"] = json!(2);
        catalog["validUntilMs"] = json!(previous["validUntilMs"].as_i64().unwrap() + 1000);
    }
    let renewed = f.api.plugin_ui_catalog().await.unwrap();
    assert_eq!(renewed, f.catalog.lock().unwrap().clone());
    assert_eq!(renewed["plugins"], previous["plugins"]);
    assert!(
        f.calls_to(operation)[1]["payload"]["digest"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );

    f.errors
        .lock()
        .unwrap()
        .insert(operation.into(), (503, "PLUGIN_PROJECTION_LAPSED".into()));
    let error = f.api.plugin_ui_catalog().await.unwrap_err();
    assert_eq!(
        crate::extension::capability::plugin_errors::machine_reason(&error),
        Some("PLUGIN_PROJECTION_LAPSED")
    );
    f.errors.lock().unwrap().remove(operation);
    f.catalog.lock().unwrap()["plugins"][0]["operations"] = json!([]);
    let changed = f.api.plugin_ui_catalog().await.unwrap();
    assert_eq!(changed["version"], renewed["version"]);
    assert_eq!(changed["plugins"][0]["operations"], json!([]));
    let envelope = http_request("q", "GET", "/polls/featured", json!({}), None);
    assert_eq!(
        answer(&bridge(&f, &session, envelope, false).await)["error"]["code"],
        "not_found"
    );
    assert!(f.calls_to("example.poll.get").is_empty());
    f.catalog.lock().unwrap()["plugins"][0]["operations"] =
        previous["plugins"][0]["operations"].clone();
    f.api.plugin_ui_catalog().await.unwrap();
    let envelope = http_request("restored", "GET", "/polls/featured", json!({}), None);
    assert_eq!(
        answer(&bridge(&f, &session, envelope, false).await)["result"]["status"],
        200
    );
    let _ = std::fs::remove_dir_all(root);
}
