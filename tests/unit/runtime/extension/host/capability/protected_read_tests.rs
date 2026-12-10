use super::*;
use crate::error::ErrorCode;

const READ_OWN: &str = "example.poll.read_own";

async fn prepare_read(f: &Fixture, kind: &str) {
    let url = f
        .api
        .plugin_host
        .file_http()
        .unwrap()
        .url_for(&format!("/private-staging/{kind}?grant=fixture"))
        .await
        .unwrap();
    f.answer(READ_OWN, vec![json!({"readUrl":url})]);
}

async fn view(f: &Fixture, session: &str, slot: &str) -> Value {
    tokio::time::timeout(
        std::time::Duration::from_secs(4),
        reply(
            f,
            session,
            "view",
            "ui.viewProtected",
            json!({"fileId":CAPTURE,"upload":slot}),
            false,
        ),
    )
    .await
    .expect("protected viewer bridge reply")
}

#[tokio::test]
async fn a_new_session_reads_a_historical_image_without_a_local_upload_record() {
    // The server's fixture retains the file. The new engine starts with its
    // default empty upload cache and has never called prepare or complete.
    let (f, bus) = prepared(&[], true, false).await;
    let mut events = bus.subscribe();
    prepare_read(&f, "sample").await;
    let session = greeted(&f).await;
    let host = async {
        let (id, request) = next_host_request(&mut events, "viewProtected").await;
        assert_eq!(request, json!({"pluginId":PLUGIN,"fileId":CAPTURE}));
        assert_eq!(
            f.api.read_protected_file(id).await.unwrap(),
            json!({"contentType":"image/jpeg","bytes":[255,216,255,217]})
        );
        complete(&f, id, json!({"opened":true})).await;
        assert_eq!(
            f.api.read_protected_file(id).await.unwrap_err().code(),
            Some(ErrorCode::InvalidParameter)
        );
    };
    let (value, ()) = tokio::join!(view(&f, &session, "sample"), host);
    assert!(
        value["result"].is_null() && value["error"].is_null(),
        "{value}"
    );
    assert!(f.calls_to("example.poll.prepare").is_empty());
    assert!(f.calls_to("example.poll.view").is_empty());
    let calls = f.calls_to(READ_OWN);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["payload"], json!({"fileId":CAPTURE}));
    assert_eq!(calls[0]["expectedAppId"], "201");
    assert_eq!(calls[0]["expectedUserId"], "u1");
}

#[tokio::test]
async fn unknown_and_ordinary_slots_are_denied_before_dispatch_and_pdf_cannot_open() {
    let (f, bus) = prepared(&[], true, false).await;
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    for slot in ["missing", "ordinary"] {
        let value = view(&f, &session, slot).await;
        assert_eq!(value["error"]["code"], "permission_denied", "{value}");
    }
    assert!(f.calls_to(READ_OWN).is_empty());
    prepare_read(&f, "pdf").await;
    let value = view(&f, &session, "sample").await;
    assert_eq!(value["error"]["code"], "unavailable", "{value}");
    assert_eq!(f.calls_to(READ_OWN).len(), 1);
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(
            event,
            SdkEvent::Plugin(PluginEvent::CapabilityRequest { .. })
        ));
    }
}

#[tokio::test]
async fn an_authenticated_user_or_app_cannot_read_another_owners_file() {
    for (app, user, status) in [("201", "u2", 422), ("202", "u1", 403)] {
        let (mut f, _) = prepared(&[], true, false).await;
        f.api.session_guard = crate::runtime::session::guard::SessionGuard::new(
            Arc::new(tokio::sync::RwLock::new(user.to_owned())),
            "protected sample",
        );
        f.api.default_app_id = app.to_owned();
        f.catalog.lock().unwrap()["appId"] = json!(app);
        // The file's backend grants access only for app 201 and user u1.
        f.errors
            .lock()
            .unwrap()
            .insert(READ_OWN.into(), (status, "ACCESS_DENIED".into()));
        let session = greeted(&f).await;
        let value = view(&f, &session, "sample").await;
        assert_eq!(value["error"]["code"], "permission_denied", "{value}");
        let calls = f.calls_to(READ_OWN);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["expectedAppId"], app);
        assert_eq!(calls[0]["expectedUserId"], user);
    }
}

#[tokio::test]
async fn a_protected_slot_cannot_dispatch_a_query_in_another_plugin() {
    let mut manifest = bundle_json();
    manifest.operations.clear();
    manifest.permissions.insert(BridgePermission::MediaRead);
    manifest.uploads = serde_json::from_value(json!([{
        "id": "sample", "accept": ["image/jpeg"], "maxBytes": 1024, "protected": true,
        "upload": {"prepareOperation": "example.poll.prepare", "completeOperation": "example.poll.complete", "purpose": "sample"},
        "readOperation": "example.other.read_own"
    }])).unwrap();
    let bytes = archive_with(16, &manifest);
    let mut served = entry(&bytes);
    served.uploads = manifest.uploads;
    served.permissions = manifest.permissions;
    let (f, _) = fixture_with(&bytes, served).await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog["plugins"][0];
        plugin["operations"] = json!(["example.other.read_own"]);
        plugin["queryOperations"] = json!(["example.other.read_own"]);
    }
    f.api.plugin_host.set(crate::runtime::extension::host::parse_profile(json!({
        "platform":"web", "kitVocabulary":flare_im_plugin_sdk_protocol::ui::engine_vocabulary(),
        "protectedViewer":true, "bundleRuntime":{"bridge":1,"engine":"browser","engineMajor":120},
    }), &Default::default()).unwrap());
    let session = greeted(&f).await;
    let value = view(&f, &session, "sample").await;
    assert_eq!(value["error"]["code"], "permission_denied", "{value}");
    assert!(f.calls_to("example.other.read_own").is_empty());
}

#[tokio::test]
async fn another_plugin_cannot_read_a_file_through_its_own_slot() {
    let mut manifest = bundle_json();
    manifest.operations.clear();
    manifest.permissions.insert(BridgePermission::MediaRead);
    manifest.uploads = serde_json::from_value(json!([{
        "id": "sample", "accept": ["image/jpeg"], "maxBytes": 1024, "protected": true,
        "upload": {"prepareOperation": "example.other.prepare", "completeOperation": "example.other.complete", "purpose": "sample"},
        "readOperation": "example.other.read_own"
    }])).unwrap();
    let bytes = archive_with(16, &manifest);
    let mut served = entry(&bytes);
    served.uploads = manifest.uploads;
    served.permissions = manifest.permissions;
    let (f, _) = fixture_with(&bytes, served).await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog["plugins"][0];
        plugin["pluginId"] = json!(OTHER);
        plugin["extensions"]["contributions"][0]["id"] = json!(TARGET);
        plugin["operations"] = json!(["example.other.read_own"]);
        plugin["queryOperations"] = json!(["example.other.read_own"]);
    }
    f.api.plugin_host.set(crate::runtime::extension::host::parse_profile(json!({
        "platform":"web", "kitVocabulary":flare_im_plugin_sdk_protocol::ui::engine_vocabulary(),
        "protectedViewer":true, "bundleRuntime":{"bridge":1,"engine":"browser","engineMajor":120},
    }), &Default::default()).unwrap());
    f.errors
        .lock()
        .unwrap()
        .insert("example.other.read_own".into(), (403, "denied".into()));
    let opened = f
        .api
        .plugin_bundle_open(json!({
            "pluginId": OTHER, "contributionId": TARGET, "presentation": "page", "locale": "en",
            "theme": {"mode": "light", "tokens": {}}
        }))
        .await
        .unwrap();
    let session = opened["sessionId"].as_str().unwrap();
    reply(&f, session, "h", "host.hello", json!({}), false).await;
    let value = view(&f, session, "sample").await;
    assert_eq!(value["error"]["code"], "permission_denied", "{value}");
    assert!(f.calls_to(READ_OWN).is_empty());
    assert_eq!(
        f.calls_to("example.other.read_own")[0]["payload"],
        json!({"fileId":CAPTURE})
    );
}
