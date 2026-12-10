use super::*;
use crate::events::{
    ConnectionPhase, ConnectionStatus, EventBus, EventReceiver, PluginEvent, SdkEvent,
};
use flare_im_plugin_sdk_protocol::bridge::BridgePermission;
use flare_im_plugin_sdk_protocol::ui::NativeCapability;

#[path = "capability_sealed_tests.rs"]
mod declarative_sealed;
#[path = "protected_read_tests.rs"]
mod protected_read;

const SEALED: &str = "example.poll.move";
const CAPTURE: &str = "file:sample-1";
const OTHER: &str = "example.other";
const TARGET: &str = "example.other.home";

async fn prepared(sealed_kinds: &[&str], viewer: bool, online: bool) -> (Fixture, EventBus) {
    let mut manifest = bundle_json();
    manifest
        .permissions
        .extend([BridgePermission::MediaRead, BridgePermission::UiNavigate]);
    manifest.capabilities.extend([
        NativeCapability::DocumentCapture,
        NativeCapability::Reauthenticate,
    ]);
    manifest.uploads = serde_json::from_value(json!([
        {
            "id": "sample", "accept": ["image/jpeg", "application/pdf"], "maxBytes": 1024, "protected": true,
            "upload": {"prepareOperation": "example.poll.prepare", "completeOperation": "example.poll.complete", "purpose": "sample"},
            "readOperation": "example.poll.read_own"
        },
        {
            "id": "ordinary", "accept": ["image/jpeg"], "maxBytes": 1024, "protected": false,
            "upload": {"prepareOperation": "example.poll.prepare", "completeOperation": "example.poll.complete", "purpose": "ordinary"},
            "readOperation": "example.poll.read_own"
        }
    ])).unwrap();
    let bytes = archive_with(16, &manifest);
    let mut served = entry(&bytes);
    served.permissions = manifest.permissions.clone();
    served.uploads = manifest.uploads;
    let (mut f, _) = fixture_with(&bytes, served).await;
    f.api.plugin_host.set(crate::runtime::extension::host::parse_profile(json!({
        "platform": "web", "kitVocabulary": flare_im_plugin_sdk_protocol::ui::engine_vocabulary(),
        "nativeAllowlist": ["documentCapture", "reauthenticate"], "sealedKinds": sealed_kinds,
        "protectedViewer": viewer, "bundleRuntime": {"bridge": 1, "engine": "browser", "engineMajor": 120},
    }), &Default::default()).unwrap());
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog["plugins"][0];
        plugin["sealedOperations"] = json!({SEALED: {
            "field": "secretValue", "kind": "password", "prompt": "Default prompt", "promptI18n": {"en": "Localized prompt"}
        }});
        plugin["extensions"]["nativeCapabilities"] = json!(["documentCapture", "reauthenticate"]);
        plugin["queryOperations"]
            .as_array_mut()
            .unwrap()
            .extend([json!("example.poll.view"), json!("example.poll.read_own")]);
        plugin["operations"].as_array_mut().unwrap().extend([
            json!("example.poll.prepare"),
            json!("example.poll.complete"),
            json!("example.poll.view"),
            json!("example.poll.read_own"),
            json!("example.poll.challenge"),
            json!("example.poll.verify"),
        ]);
        plugin["transientOperations"]
            .as_array_mut()
            .unwrap()
            .extend([
                json!("example.poll.challenge"),
                json!("example.poll.verify"),
            ]);
        plugin["extensions"]["contributions"][0]["source"] =
            json!({"operation": "example.poll.view"});
        let schema = &mut plugin["extensions"]["contributions"][0]["schema"];
        schema["inputs"] = json!([{
            "id": "sample", "kind": "document", "label": "Sample", "side": "front",
            "file": {"accept": ["image/jpeg"], "maxBytes": 1024, "upload": {"prepareOperation": "example.poll.prepare", "completeOperation": "example.poll.complete", "purpose": "sample"}},
        }]);
        schema["actions"] = json!([
            {"id": "capture", "label": "Capture", "target": {"kind": "native", "capability": "documentCapture", "params": {"side": "front"}, "into": "sample"}},
            {"id": "submit", "label": "Submit", "form": ["sample"], "target": {"kind": "operation", "operation": "example.poll.other"}},
        ]);
        plugin["navigationTargets"] = json!([OTHER, "@target", "@missing"]);
        plugin["dependencyAliases"] = json!({"target": OTHER});
        let mut dependency = plugin.clone();
        dependency["pluginId"] = json!(OTHER);
        dependency["extensions"] = json!({"platforms": ["web"], "contributions": [{
            "kind": "page", "id": TARGET, "schemaVersion": 1, "requiredPermissions": [], "schema": {"title": "Target"},
        }]});
        for key in [
            "sealedOperations",
            "operations",
            "queryOperations",
            "transientOperations",
            "navigationTargets",
            "dependencyAliases",
        ] {
            dependency.as_object_mut().unwrap().remove(key);
        }
        dependency["operations"] = json!([]);
        catalog["plugins"].as_array_mut().unwrap().push(dependency);
    }
    let bus = EventBus::new();
    f.api.bus = Some(bus.clone());
    let mut status = ConnectionStatus::idle(false);
    if online {
        status.phase = ConnectionPhase::Online;
    }
    f.api.link_status = Some(Arc::new(arc_swap::ArcSwap::from_pointee(status)));
    (f, bus)
}

async fn next_host_request(events: &mut EventReceiver, expected: &str) -> (u64, Value) {
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            if let SdkEvent::Plugin(PluginEvent::CapabilityRequest {
                request_id,
                method,
                request,
            }) = events.recv().await.unwrap()
            {
                assert_eq!(method, expected);
                return (request_id, request);
            }
        }
    })
    .await
    .expect("host request was published")
}

async fn reply(
    f: &Fixture,
    session: &str,
    id: &str,
    method: &str,
    params: Value,
    gesture: bool,
) -> Value {
    answer(&bridge(f, session, request(id, method, params), gesture).await)
}

fn sealed(command_id: &str, input: Value) -> Value {
    json!({"commandId": command_id, "operation": SEALED, "input": input})
}

async fn complete(f: &Fixture, request_id: u64, response: Value) {
    assert!(
        f.api
            .plugin_host
            .capability_host
            .requests
            .complete(request_id, response)
    );
}

#[tokio::test]
async fn sealed_refuses_normal_command_prepopulated_field_no_gesture_and_offline() {
    let (f, bus) = prepared(&["password"], true, false).await;
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    let command = http_request("command", "POST", "/move", json!({}), Some("command"));
    let rejected = answer(&bridge(&f, &session, command, true).await);
    assert_eq!(rejected["error"]["code"], "not_found");
    for (id, input, gesture, code) in [
        (
            "field",
            json!({"secretValue": null}),
            true,
            "invalid_params",
        ),
        ("gesture", json!({}), false, "gesture_required"),
        ("offline", json!({}), true, "offline"),
    ] {
        let result = reply(&f, &session, id, "sealed.run", sealed(id, input), gesture).await;
        assert_eq!(result["error"]["code"], code);
    }
    assert!(f.calls_to(SEALED).is_empty());
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(
            event,
            SdkEvent::Plugin(PluginEvent::CapabilityRequest { .. })
        ));
    }
}

#[tokio::test]
async fn sealed_cancel_and_unknown_outcome_never_replay() {
    let (f, bus) = prepared(&["password"], true, true).await;
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    for (id, host_reply, error, send_count) in [
        ("cancel", json!({"cancelled": true}), "cancelled", 0),
        (
            "lost",
            json!({"secret": "fixture-marker"}),
            "outcome_unknown",
            1,
        ),
    ] {
        f.errors
            .lock()
            .unwrap()
            .insert(SEALED.into(), (0, String::new()));
        let call = reply(&f, &session, id, "sealed.run", sealed(id, json!({})), true);
        let host = async {
            let (request_id, prompt) = next_host_request(&mut events, "collectSealed").await;
            assert_eq!(
                prompt,
                json!({"pluginId": PLUGIN, "kind": "password", "prompt": "Localized prompt"})
            );
            complete(&f, request_id, host_reply).await;
        };
        let (result, ()) = tokio::join!(call, host);
        assert_eq!(result["error"]["code"], error);
        assert_eq!(f.calls_to(SEALED).len(), send_count);
    }
    assert!(
        f.api
            .plugin_host
            .capability_host
            .requests
            .waiting()
            .is_empty()
    );
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sealed_secret_is_sent_once_and_absent_from_sqlite_and_the_bridge() {
    use crate::infrastructure::persistence::sqlite::{
        SqlitePluginBundleStorageRepo, SqlitePluginCommandRepo, init_schema,
    };
    let (mut f, bus) = prepared(&["password"], false, true).await;
    let mut events = bus.subscribe();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    f.api.plugin_commands = Some(Arc::new(SqlitePluginCommandRepo::new(pool.clone())));
    f.api.plugin_bundle_storage = Arc::new(SqlitePluginBundleStorageRepo::new(pool.clone()));
    let session = greeted(&f).await;
    assert!(
        reply(
            &f,
            &session,
            "stored",
            "storage.set",
            json!({"key":"flag", "value":"visible"}),
            false
        )
        .await["error"]
            .is_null()
    );
    f.answer(SEALED, vec![json!({"done": true})]);
    let call = reply(
        &f,
        &session,
        "submit",
        "sealed.run",
        sealed("attempt-1", json!({"label": "one"})),
        true,
    );
    let host = async {
        let (request_id, _) = next_host_request(&mut events, "collectSealed").await;
        complete(&f, request_id, json!({"secret": "fixture-marker"})).await;
    };
    let (result, ()) = tokio::join!(call, host);
    assert_eq!(
        result["result"],
        json!({"data": {"done": true}, "commandId": "attempt-1"})
    );
    let sent = f.calls_to(SEALED);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["payload"],
        json!({"label":"one", "secretValue":"fixture-marker", "commandId":"attempt-1"})
    );
    let journal: Vec<String> = sqlx::query_scalar("SELECT command_json FROM plugin_commands_v1")
        .fetch_all(&pool)
        .await
        .unwrap();
    let storage: Vec<String> = sqlx::query_scalar("SELECT value FROM plugin_bundle_storage")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(journal.is_empty());
    assert_eq!(storage, vec!["\"visible\""]);
}

#[tokio::test]
async fn navigation_resolves_the_dependency_and_refuses_missing_alias_or_page() {
    let (f, _) = prepared(&[], false, false).await;
    let session = greeted(&f).await;
    let route = bridge(
        &f,
        &session,
        request(
            "nav",
            "ui.navigate",
            json!({"pluginId":"@target", "page": "home"}),
        ),
        false,
    )
    .await;
    assert_eq!(
        route["host"]["params"],
        json!({"pluginId":OTHER, "page":TARGET})
    );
    let finished = f
        .api
        .plugin_bundle_host_result(
            json!({"sessionId": session, "id": "nav", "result": {"conclusion": true}}),
        )
        .await
        .unwrap();
    assert_eq!(answer(&finished)["result"], json!({}));
    for (id, target, page) in [
        ("unknown-alias", "@missing", "home"),
        ("unknown-page", OTHER, "missing"),
    ] {
        let result = reply(
            &f,
            &session,
            id,
            "ui.navigate",
            json!({"pluginId": target, "page": page}),
            false,
        )
        .await;
        assert_eq!(result["error"]["code"], "not_found");
    }
}

#[tokio::test]
async fn hello_excludes_methods_the_host_did_not_declare() {
    let (f, _) = prepared(&[], false, true).await;
    let opened = open(&f).await;
    let session = opened["sessionId"].as_str().unwrap();
    let hello = reply(&f, session, "h", "host.hello", json!({}), false).await;
    let result = &hello["result"];
    assert_eq!(result["sealedKinds"], json!([]));
    for method in [
        "sealed.run",
        "ui.viewProtected",
        "flow.start",
        "flow.complete",
    ] {
        assert!(
            !result["methods"]
                .as_array()
                .unwrap()
                .contains(&json!(method))
        );
    }
    assert_eq!(
        result["capabilities"],
        json!(["reauthenticate", "documentCapture"])
    );
    let sealed = reply(
        &f,
        session,
        "sealed",
        "sealed.run",
        sealed("unused", json!({})),
        true,
    )
    .await;
    assert_eq!(sealed["error"]["code"], "unavailable");
    let viewer = reply(
        &f,
        session,
        "viewer",
        "ui.viewProtected",
        json!({"fileId":CAPTURE,"upload":"sample"}),
        false,
    )
    .await;
    assert_eq!(viewer["error"]["code"], "unavailable");
}

#[tokio::test]
async fn document_capture_returns_only_a_protected_file_reference() {
    use sha2::{Digest, Sha256};
    let (f, bus) = prepared(&[], true, false).await;
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    let image = [0xFFu8, 0xD8, 0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9];
    let base = f
        .api
        .plugin_host
        .file_http()
        .unwrap()
        .url_for("/")
        .await
        .unwrap();
    let upload_url = format!(
        "{}/private-staging/sample?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature={}",
        base.trim_end_matches('/'),
        "a".repeat(64)
    );
    f.answer(
        "example.poll.prepare",
        vec![
            json!({"fileId": CAPTURE, "ready": false, "contentType":"image/jpeg", "uploadUrl": upload_url,
        "sizeBytes":image.len(), "sha256":hex::encode(Sha256::digest(image))}),
        ],
    );
    f.answer("example.poll.complete", vec![json!({"fileId":CAPTURE})]);
    let call = reply(
        &f,
        &session,
        "capture",
        "host.capability",
        json!({"name":"documentCapture", "params":{"upload":"sample"}}),
        true,
    );
    let host = async {
        let (id, _) = next_host_request(&mut events, "consent").await;
        complete(&f, id, json!({"decision":"once"})).await;
        let (id, prompt) = next_host_request(&mut events, "captureDocument").await;
        assert_eq!(prompt["side"], "front");
        complete(
            &f,
            id,
            json!({"file":{"fileName":"sample.jpg", "contentType":"image/jpeg", "bytes":image}}),
        )
        .await;
    };
    let (capture, ()) = tokio::join!(call, host);
    assert_eq!(
        capture["result"],
        json!({"fileId":CAPTURE,"contentType":"image/jpeg","size":image.len()}),
        "capture response {capture}"
    );
    assert_eq!(f.uploads.lock().unwrap()[0].2, image);
    assert_eq!(f.calls_to("example.poll.complete").len(), 1);
    let media = reply(
        &f,
        &session,
        "media",
        "media.read",
        json!({"fileId":CAPTURE}),
        false,
    )
    .await;
    assert_eq!(media["error"]["code"], "not_found");

}

#[tokio::test]
async fn reauthentication_calls_only_approved_transient_steps_and_returns_completion_data() {
    let (f, bus) = prepared(&["pin"], false, true).await;
    f.catalog.lock().unwrap()["plugins"][0]["sealedOperations"]["example.poll.verify"] = json!({
        "field": "newCode", "kind": "pin", "prompt": "Enter new code",
        "confirmation": {"field": "repeatedCode", "prompt": "Confirm new code"}
    });
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    let params = json!({"action":"confirm", "purpose":"sample", "expectedRevision":"5", "challengeOperation": "example.poll.challenge", "completeOperation":"example.poll.verify"});
    let mut invalid = params.clone();
    invalid["completeOperation"] = json!(SEALED);
    let bad = reply(
        &f,
        &session,
        "bad",
        "host.capability",
        json!({"name":"reauthenticate", "params":invalid}),
        true,
    )
    .await;
    assert_eq!(bad["error"]["code"], "permission_denied");
    assert!(f.calls_to("example.poll.challenge").is_empty());
    f.answer(
        "example.poll.challenge",
        vec![json!({"challengeId": "sample-1"}); 2],
    );
    f.answer("example.poll.verify", vec![json!({"done": true})]);
    for (id, repeated) in [("mismatch", "456789"), ("good", "234567")] {
        let call = reply(
            &f,
            &session,
            id,
            "host.capability",
            json!({"name":"reauthenticate", "params":params}),
            true,
        );
        let host = async {
            let (id, request) = next_host_request(&mut events, "reauthenticate").await;
            assert_eq!(request["challenge"], json!({"challengeId":"sample-1"}));
            assert_eq!(request["completeOperation"], "example.poll.verify");
            complete(&f, id, json!({"completion":{"expectedRevision":"5", "challengeId":"sample-1", "proof":"sample-proof"}})).await;
            for (prompt, code) in [("Enter new code", "234567"), ("Confirm new code", repeated)] {
                let (id, request) = next_host_request(&mut events, "collectSealed").await;
                assert_eq!(request["prompt"], prompt);
                assert_eq!(request["kind"], "pin");
                assert!(f.calls_to("example.poll.verify").is_empty());
                complete(&f, id, json!({"secret":code})).await;
            }
        };
        let (result, ()) = tokio::join!(call, host);
        if id == "good" {
            assert_eq!(result["result"], json!({"data": {"done": true}}));
        } else {
            assert_eq!(result["error"]["code"], "invalid_params");
            assert!(f.calls_to("example.poll.verify").is_empty());
        }
    }
    assert_eq!(f.calls_to("example.poll.challenge").len(), 2);
    let calls = f.calls_to("example.poll.verify");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["payload"], json!({
        "expectedRevision":"5", "challengeId":"sample-1", "proof":"sample-proof",
        "newCode":"234567", "repeatedCode":"234567"
    }));
}
