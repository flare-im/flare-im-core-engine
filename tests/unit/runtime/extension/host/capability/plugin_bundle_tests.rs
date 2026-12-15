//! Web bundle pages through `CapabilityApi` against the local dispatch
//! endpoint of the page tests: opening through the host delivery interface, the bridge
//! end to end (query, command journal, transient operations, storage,
//! host-drawn requests, gestures), withdrawal closing the page, and rollback.
use super::page_tests::Fixture;
use super::*;
use flare_im_plugin_sdk_protocol::bundle::{
    BundleManifest, WebBundleDecl, sha256_hex, write_archive,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::extension::capability::bundle::provider::{
    BundleDelivery, BundleDeliveryError, BundleLease, DeliveredBundle,
};

struct FixtureDelivery {
    root: PathBuf,
    archives: Mutex<BTreeMap<String, Vec<u8>>>,
    prefetched: Mutex<BTreeSet<String>>,
    referenced: Mutex<BTreeSet<String>>,
}

impl FixtureDelivery {
    fn add(&self, bytes: &[u8]) {
        self.archives
            .lock()
            .unwrap()
            .insert(sha256_hex(bytes), bytes.to_owned());
    }
}

#[async_trait::async_trait]
impl BundleDelivery for FixtureDelivery {
    async fn open(
        &self,
        decl: &WebBundleDecl,
    ) -> std::result::Result<DeliveredBundle, BundleDeliveryError> {
        use flare_im_plugin_sdk_protocol::bundle::unpack_archive;
        let archives = self.archives.lock().unwrap();
        let bytes = archives
            .get(&decl.sha256)
            .ok_or(BundleDeliveryError::Unavailable)?;
        let unpacked = unpack_archive(bytes, &decl.sha256, decl.size)
            .map_err(|_| BundleDeliveryError::Rejected)?;
        Ok(DeliveredBundle {
            manifest: unpacked.manifest,
            root: self.root.join(&decl.sha256),
            files: unpacked.index,
            lease: BundleLease::new(()),
        })
    }

    async fn prefetch(
        &self,
        decl: &WebBundleDecl,
    ) -> std::result::Result<bool, BundleDeliveryError> {
        if !self.archives.lock().unwrap().contains_key(&decl.sha256) {
            return Err(BundleDeliveryError::Unavailable);
        }
        Ok(self.prefetched.lock().unwrap().insert(decl.sha256.clone()))
    }

    fn mark_referenced(&self, digests: &BTreeSet<String>) {
        self.referenced.lock().unwrap().clone_from(digests);
    }
}

fn install_fixture_delivery(
    api: &CapabilityApi,
    root: &Path,
    bytes: &[u8],
) -> Arc<FixtureDelivery> {
    let delivery = Arc::new(FixtureDelivery {
        root: root.into(),
        archives: Mutex::default(),
        prefetched: Mutex::default(),
        referenced: Mutex::default(),
    });
    delivery.add(bytes);
    assert!(api.plugin_host.bundles.install_delivery(delivery.clone()));
    delivery
}

const PLUGIN: &str = "example.poll";

#[path = "plugin_bundle_p1_tests.rs"]
mod p1;
#[path = "plugin_bundle_p2_tests.rs"]
mod p2;
#[path = "capability_reauthentication_tests.rs"]
mod reauthentication;

#[path = "bundle_upload_tests.rs"]
mod bundle_upload;
#[path = "plugin_http_tests.rs"]
mod http_tests;

fn bundle_json() -> BundleManifest {
    serde_json::from_value(json!({
        "id": "board", "entry": "index.html", "bridge": 1,
        "permissions": ["plugin.http", "storage", "clipboard"],
        "operations": ["example.poll.get", "example.poll.move", "example.poll.pay"],
        "capabilities": [], "locales": ["en"]
    }))
    .unwrap()
}

fn archive(filler: usize) -> Vec<u8> {
    archive_with(filler, &bundle_json())
}

fn archive_with(filler: usize, manifest: &BundleManifest) -> Vec<u8> {
    let mut files = BTreeMap::new();
    files.insert(
        "index.html".to_owned(),
        b"<!doctype html><script src=\"app.js\"></script>".to_vec(),
    );
    files.insert("app.js".to_owned(), vec![b'x'; filler]);
    write_archive(manifest, &files).unwrap()
}

/// The catalog entry of `bytes`: the app approved query, command and
/// storage, not the clipboard.
fn entry(bytes: &[u8]) -> WebBundleDecl {
    let sha256 = sha256_hex(bytes);
    serde_json::from_value(json!({
        "id": "board", "sha256": sha256, "size": bytes.len(), "bridge": 1,
        "urls": ["https://mirror.example.com/board.fwb"],
        "files": format!("https://sandbox.example.com/b/{sha256}/"),
        "permissions": ["plugin.http", "storage"]
    }))
    .unwrap()
}

/// A catalog whose page opens `entry` (or, without it, the declarative variant).
fn catalog(entry: Option<&WebBundleDecl>, version: &str) -> Value {
    let mut page = json!({"kind": "page", "id": "example.poll.board", "schemaVersion": 1,
        "requiredPermissions": [],
        "schema": {"title": "Board", "fields": [], "actions": []}});
    let mut web_bundles = json!([]);
    if let Some(entry) = entry {
        page["variant"] = json!("board");
        page["bundle"] = json!({"id": "board", "route": "/"});
        web_bundles = json!([entry]);
    } else {
        page["variant"] = json!("basic");
    }
    json!({
        "appId": "201", "version": 1,
        "validUntilMs": chrono::Utc::now().timestamp_millis() + 600_000,
        "plugins": [{
            "pluginId": PLUGIN, "version": version,
            "manifestDigest": format!("sha256:{}", "b".repeat(64)), "grantRevision": 1,
            "extensions": {"platforms": ["web"], "contributions": [page],
                "webBundles": web_bundles},
            "operations": ["example.poll.get", "example.poll.move", "example.poll.pay",
                           "example.poll.other"],
            "httpRoutes": {
                "example.poll.get": {"method":"GET","path":"/polls/{pollId}","audience":"user"},
                "example.poll.move": {"method":"POST","path":"/move","audience":"user","maxBodyBytes":128},
                "example.poll.pay": {"method":"POST","path":"/pay","audience":"user"},
                "example.poll.other": {"method":"GET","path":"/other","audience":"user"}
            },
            "errors": [{"code":"example.poll.closed","status":409,"retryable":false,
                "messages":{"en":"Closed","zh-CN":"已关闭"}}],
            "queryOperations": ["example.poll.get"],
            "transientOperations": ["example.poll.pay"]
        }],
        "unavailable": []
    })
}

/// A web host with a bundle runtime, a cache under a temporary root holding
/// `bytes`, and a catalog serving it.
async fn fixture(bytes: &[u8]) -> (Fixture, PathBuf) {
    let (fixture, root, _) = fixture_with_delivery(bytes, entry(bytes)).await;
    (fixture, root)
}

/// [`fixture`] serving `served` (the catalog entry of `bytes`).
async fn fixture_with(bytes: &[u8], served: WebBundleDecl) -> (Fixture, PathBuf) {
    let (fixture, root, _) = fixture_with_delivery(bytes, served).await;
    (fixture, root)
}

async fn fixture_with_delivery(
    bytes: &[u8],
    served: WebBundleDecl,
) -> (Fixture, PathBuf, Arc<FixtureDelivery>) {
    let f = Fixture::new().await;
    let kit = serde_json::to_value(flare_im_plugin_sdk_protocol::ui::engine_vocabulary()).unwrap();
    let profile = crate::runtime::extension::host::parse_profile(
        json!({"platform": "web", "kitVocabulary": kit,
               "bundleRuntime": {"bridge": 1, "engine": "browser", "engineMajor": 120}}),
        &crate::runtime::extension::host::AppIdentity::default(),
    )
    .unwrap();
    f.api.plugin_host.set(profile);
    let root = std::env::temp_dir().join(format!(
        "flare-bundle-api-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let delivery = install_fixture_delivery(&f.api, &root, bytes);
    *f.catalog.lock().unwrap() = catalog(Some(&served), "0.2.0");
    (f, root, delivery)
}

async fn open_with_card(f: &Fixture, presentation: &str, message_id: Option<&str>) -> Value {
    f.api
        .plugin_bundle_open(json!({
            "pluginId": PLUGIN, "contributionId": "example.poll.board",
            "conversation": {"id": "conversation-1", "type": "group"},
            "presentation": presentation, "arguments": {"messageId": message_id},
            "locale": "en", "theme": {"mode": "light", "tokens": {}}
        }))
        .await
        .unwrap()
}

async fn open(f: &Fixture) -> Value {
    open_with_card(f, "page", None).await
}

async fn bridge(f: &Fixture, session: &str, envelope: Value, gesture: bool) -> Value {
    f.api
        .plugin_bundle_bridge(json!({
            "sessionId": session, "envelope": envelope.to_string(), "userGesture": gesture
        }))
        .await
        .unwrap()
}

fn answer(reply: &Value) -> Value {
    serde_json::from_str(reply["envelope"].as_str().unwrap()).unwrap()
}

fn request(id: &str, method: &str, params: Value) -> Value {
    json!({"bridge": 1, "id": id, "type": "request", "method": method, "params": params})
}

async fn greeted(f: &Fixture) -> String {
    let opened = open(f).await;
    let session = opened["sessionId"].as_str().unwrap().to_owned();
    let hello = answer(&bridge(f, &session, request("h", "host.hello", json!({})), false).await);
    assert_eq!(hello["result"]["pluginId"], PLUGIN);
    session
}

#[tokio::test]
async fn opening_serves_the_delivered_files_with_the_policy_and_the_grant() {
    let bytes = archive(16);
    let (f, root) = fixture(&bytes).await;
    let opened = open(&f).await;
    let sha256 = sha256_hex(&bytes);
    assert_eq!(
        opened["root"],
        root.join(&sha256).to_string_lossy().as_ref()
    );
    assert_eq!(opened["entry"], "index.html");
    assert_eq!(opened["origin"], "null", "web pages are opaque");
    let csp = opened["csp"].as_str().unwrap();
    assert!(
        csp.contains("connect-src 'none'")
            && csp.contains("script-src https://sandbox.example.com;")
    );
    let files: Vec<&str> = opened["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, vec!["app.js", "bundle.json", "index.html"]);
    // bundle.json ∩ app approval: no clipboard.
    assert_eq!(
        opened["hello"]["permissions"],
        json!(["plugin.http", "storage"])
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn bundle_open_request_remembers_only_catalog_refusals() {
    let (f, _) = fixture(&archive(16)).await;
    let place = json!({
        "presentation":"detail", "pluginId":PLUGIN, "contributionId":"example.poll.board",
        "conversationId":"conversation-1", "conversationType":"group", "locale":"en",
        "messageId":"message-1", "payload":{"value":7}
    });
    let expected = json!({"request":{
        "presentation":"detail", "pluginId":PLUGIN, "contributionId":"example.poll.board",
        "conversation":{"id":"conversation-1", "type":"group"}, "locale":"en",
        "arguments":{"messageId":"message-1","value":7}
    }});
    assert_eq!(
        f.api
            .plugin_bundle_open_request(place.clone())
            .await
            .unwrap(),
        expected
    );
    let fallback =
        |reason| json!({"pluginId":PLUGIN,"contributionId":"example.poll.board","reason":reason});
    assert_eq!(
        f.api
            .plugin_bundle_fell_back(fallback("unavailable"))
            .await
            .unwrap(),
        json!({"declarative":false})
    );
    assert_eq!(
        f.api
            .plugin_bundle_open_request(place.clone())
            .await
            .unwrap(),
        expected
    );
    assert_eq!(
        f.api
            .plugin_bundle_fell_back(fallback("unsupported"))
            .await
            .unwrap(),
        json!({"declarative":true})
    );
    assert_eq!(
        f.api
            .plugin_bundle_open_request(place.clone())
            .await
            .unwrap(),
        json!({})
    );
    f.api.invalidate_plugin_catalog().await.unwrap();
    assert_eq!(
        f.api.plugin_bundle_open_request(place).await.unwrap(),
        expected
    );
}

#[tokio::test]
async fn bundle_open_request_follows_the_local_catalog_without_reading_it() {
    let bytes = archive(16);
    let (f, _) = fixture(&bytes).await;
    let place = json!({"presentation":"page", "pluginId":PLUGIN,
        "contributionId":"example.poll.board", "locale":"en"});
    let open_request = || async {
        f.api
            .plugin_bundle_open_request(place.clone())
            .await
            .unwrap()
    };
    *f.catalog.lock().unwrap() = catalog(None, "0.3.0");
    f.api.refresh_catalog_for_test().await;
    let reads = f.calls.lock().unwrap().len();
    assert_eq!(open_request().await, json!({}));
    *f.catalog.lock().unwrap() = catalog(Some(&entry(&bytes)), "0.4.0");
    f.api.refresh_catalog_for_test().await;
    assert!(open_request().await.get("request").is_some());
    assert_eq!(
        f.calls.lock().unwrap().len(),
        reads + 1,
        "only the refresh read the catalog"
    );
}

#[tokio::test]
async fn bundle_host_event_reaches_only_the_subscribed_session() {
    let (f, _) = fixture(&archive(16)).await;
    let session = greeted(&f).await;
    let other = greeted(&f).await;
    let subscribed = bridge(
        &f,
        &session,
        request(
            "sub",
            "events.subscribe",
            json!({"topics":["visibility.changed"]}),
        ),
        false,
    )
    .await;
    assert!(answer(&subscribed).get("error").is_none());
    let event = json!({"event":"visibility.changed","payload":{"visible":false}});
    let delivered = f.api.plugin_bundle_host_event(event.clone()).await.unwrap();
    let deliveries = delivered["deliveries"].as_array().unwrap();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0]["sessionId"], session);
    assert_eq!(
        answer(&deliveries[0]),
        json!({
            "bridge":1, "type":"event", "event":"visibility.changed", "payload":{"visible":false}
        })
    );
    let mut targeted = event;
    targeted["sessionId"] = json!(other);
    assert_eq!(
        f.api.plugin_bundle_host_event(targeted).await.unwrap(),
        json!({"deliveries":[]})
    );
    assert!(
        f.api
            .plugin_bundle_host_event(json!({"event":"catalog.changed","payload":{}}))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn bundle_prefetch_only_fetches_entry_bundles_and_cancels_when_metered() {
    let bytes = archive(16);
    let (f, _, delivery) = fixture_with_delivery(&bytes, entry(&bytes)).await;
    f.catalog.lock().unwrap()["plugins"][0]["extensions"]["contributions"]
        .as_array_mut().unwrap().push(json!({
            "kind":"account-entry","id":"example.poll.entry","schemaVersion":1,
            "requiredPermissions":[],"schema":{"title":"Board","fields":[],
            "actions":[{"id":"open","label":"Open","target":{"kind":"page","page":"example.poll.board"}}]}
        }));
    assert_eq!(
        f.api
            .plugin_bundle_prefetch(json!({"wifi":true,"idle":false}))
            .await
            .unwrap(),
        json!({"fetched":0})
    );
    assert!(delivery.prefetched.lock().unwrap().is_empty());
    assert_eq!(
        f.api
            .plugin_bundle_prefetch(json!({"wifi":true,"idle":true}))
            .await
            .unwrap(),
        json!({"fetched":1})
    );
    assert_eq!(
        *delivery.prefetched.lock().unwrap(),
        BTreeSet::from([sha256_hex(&bytes)])
    );
    assert_eq!(
        f.api
            .plugin_bundle_prefetch(json!({"wifi":true,"idle":true}))
            .await
            .unwrap(),
        json!({"fetched":0})
    );

    delivery.prefetched.lock().unwrap().clear();
    tokio::time::pause();
    let (idle, metered) = tokio::join!(biased;
        f.api.plugin_bundle_prefetch_when_idle(json!({"unmetered":true})),
        f.api.plugin_bundle_prefetch_when_idle(json!({"unmetered":false})),
    );
    assert_eq!(metered.unwrap(), json!({"fetched":0}));
    assert_eq!(idle.unwrap(), json!({"fetched":0,"superseded":true}));
    assert!(delivery.prefetched.lock().unwrap().is_empty());
    assert_eq!(
        f.api
            .plugin_bundle_prefetch_when_idle(json!({"unmetered":true}))
            .await
            .unwrap(),
        json!({"fetched":1})
    );
    assert_eq!(
        *delivery.prefetched.lock().unwrap(),
        BTreeSet::from([sha256_hex(&bytes)])
    );
}

fn http_request(
    id: &str,
    method: &str,
    path: &str,
    fields: Value,
    command_id: Option<&str>,
) -> Value {
    let field = if matches!(method, "GET" | "HEAD") {
        "query"
    } else {
        "body"
    };
    let mut envelope = request(
        id,
        "plugin.http",
        json!({"method": method, "path": path, (field): fields}),
    );
    if let Some(id) = command_id {
        envelope["commandId"] = json!(id);
    }
    envelope
}

#[tokio::test]
async fn http_routes_merge_query_and_path_and_keep_host_card_provenance() {
    let (f, root) = fixture(&archive(16)).await;
    f.answer("example.poll.get", vec![json!({"done": 3})]);
    let opened = open_with_card(&f, "detail", Some("server-card")).await;
    let session = opened["sessionId"].as_str().unwrap();
    bridge(&f, session, request("h", "host.hello", json!({})), false).await;
    let envelope = http_request("q", "GET", "/polls/a%20b", json!({"page": 2}), None);
    let result = answer(&bridge(&f, session, envelope, false).await);
    assert_eq!(result["result"], json!({"status":200,"body":{"done":3}}));
    let sent = &f.calls_to("example.poll.get")[0];
    assert_eq!(sent["payload"], json!({"pollId":"a b","page":2}));
    assert_eq!(sent["messageId"], "server-card");
    assert_eq!(sent["conversationId"], "conversation-1");

    for (index, (method, path, body, id, error)) in [
        ("GET", "/other", json!({}), None, "not_found"),
        ("GET", "/move", json!({}), None, "not_found"),
        ("POST", "/pay", json!({}), Some("c1"), "not_found"),
        (
            "GET",
            "/polls/abc",
            json!({"pollId":"override"}),
            None,
            "invalid_params",
        ),
        ("POST", "/move", json!({}), None, "invalid_params"),
        (
            "POST",
            "/move",
            json!({"x":"x".repeat(128)}),
            Some("c1"),
            "payload_too_large",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let envelope = http_request(&format!("bad{index}"), method, path, body, id);
        let refused = answer(&bridge(&f, session, envelope, false).await);
        assert_eq!(refused["error"]["code"], error, "{path}");
    }
    assert!(f.calls_to("example.poll.move").is_empty());
    assert!(f.calls_to("example.poll.pay").is_empty());
    assert!(f.calls_to("example.poll.other").is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn http_command_passes_only_the_effective_command_id() {
    let (f, root) = fixture(&archive(16)).await;
    let session = greeted(&f).await;
    for (id, envelope_id, key) in [
        ("c1", "page-command-1", Some("business-key")),
        ("c2", "page-command-2", Some("business-key")),
        ("c3", "page-command-3", None),
    ] {
        let mut envelope =
            http_request(id, "POST", "/move", json!({"task":"t1"}), Some(envelope_id));
        if let Some(key) = key {
            envelope["params"]["idempotencyKey"] = json!(key);
        }
        let result = answer(&bridge(&f, &session, envelope, false).await);
        assert_eq!(result["id"], id);
        assert_eq!(result["result"], json!({"status":200,"body":{}}));
    }
    let calls = f.calls_to("example.poll.move");
    assert_eq!(calls.len(), 3);
    for (call, expected) in calls
        .iter()
        .zip(["business-key", "business-key", "page-command-3"])
    {
        assert_eq!(call["payload"], json!({"task":"t1", "commandId":expected}));
    }

    for field in ["commandId", "idempotencyKey"] {
        let envelope = http_request(
            field,
            "POST",
            "/move",
            json!({(field): "spoof"}),
            Some("page-command"),
        );
        let refused = answer(&bridge(&f, &session, envelope, false).await);
        assert_eq!(refused["error"]["code"], "invalid_params", "{field}");
    }
    assert_eq!(f.calls_to("example.poll.move").len(), 3);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn http_batch_answers_in_order() {
    let (f, root) = fixture(&archive(16)).await;
    let session = greeted(&f).await;
    f.answer("example.poll.get", vec![json!({"done":3})]);
    let batch = request(
        "batch",
        "plugin.batch",
        json!({"requests":[
            {"path":"/polls/a"}, {"path":"/unoffered"}, {"path":"/polls/b"}
        ]}),
    );
    let result = answer(&bridge(&f, &session, batch, false).await);
    assert_eq!(
        result["result"]["results"][0]["result"]["body"],
        json!({"done":3})
    );
    assert_eq!(result["result"]["results"][1]["error"]["status"], 404);
    assert_eq!(
        result["result"]["results"][2]["result"]["body"],
        json!({"done":3})
    );
    assert_eq!(f.calls_to("example.poll.get").len(), 2);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn storage_is_the_plugins_own_and_ui_requests_go_to_the_host() {
    let bytes = archive(16);
    let (f, root) = fixture(&bytes).await;
    let session = greeted(&f).await;
    let set = answer(
        &bridge(
            &f,
            &session,
            request(
                "s",
                "storage.set",
                json!({"key": "draft", "value": {"x": 1}}),
            ),
            false,
        )
        .await,
    );
    assert_eq!(set["result"], json!({}));
    let get = answer(
        &bridge(
            &f,
            &session,
            request("g", "storage.get", json!({"key": "draft"})),
            false,
        )
        .await,
    );
    assert_eq!(get["result"], json!({"value": {"x": 1}}));
    // A confirmation is drawn by the host and answered through host_result.
    let handed = bridge(
        &f,
        &session,
        request("k", "ui.confirm", json!({"title": "Move?"})),
        false,
    )
    .await;
    assert_eq!(handed["host"]["method"], "ui.confirm");
    assert_eq!(handed["host"]["id"], "k");
    let confirmed = f
        .api
        .plugin_bundle_host_result(json!({"sessionId": session, "id": "k",
            "result": {"confirmed": true}}))
        .await
        .unwrap();
    assert_eq!(answer(&confirmed)["result"], json!({"confirmed": true}));
    // Answered once.
    assert!(
        f.api
            .plugin_bundle_host_result(json!({"sessionId": session, "id": "k",
                "result": {"confirmed": true}}))
            .await
            .is_err()
    );
    // The clipboard was asked for in bundle.json but not approved.
    let clip = answer(
        &bridge(
            &f,
            &session,
            request("c", "clipboard.write", json!({"text": "x"})),
            true,
        )
        .await,
    );
    assert_eq!(clip["error"]["code"], "permission_denied");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn removed_native_capability_is_absent_from_hello_and_rejected_on_invoke() {
    let bytes = archive(16);
    let (f, root) = fixture(&bytes).await;
    let opened = open(&f).await;
    let session = opened["sessionId"].as_str().unwrap();
    let hello = answer(
        &bridge(
            &f,
            session,
            request("hello", "host.hello", json!({})),
            false,
        )
        .await,
    );
    assert_eq!(hello["result"]["capabilities"], json!([]));
    assert!(
        !hello["result"]["methods"]
            .as_array()
            .unwrap()
            .contains(&json!("host.capability"))
    );
    assert!(
        serde_json::from_value::<flare_im_plugin_sdk_protocol::ui::NativeCapability>(json!(
            "paymentConfirmation"
        ))
        .is_err()
    );
    let refused = answer(
        &bridge(
            &f,
            session,
            request(
                "p",
                "host.capability",
                json!({"name": "paymentConfirmation",
                "params": {"orderId": "order-1"}}),
            ),
            true,
        )
        .await,
    );
    assert_eq!(refused["error"]["code"], "invalid_params");
    assert!(f.calls_to("example.poll.pay").is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn qr_scanning_uses_the_grant_gesture_and_host_and_discards_late_results() {
    use crate::events::{EventBus, PluginEvent, SdkEvent};
    use flare_im_plugin_sdk_protocol::ui::NativeCapability;
    let mut manifest = bundle_json();
    manifest.capabilities.insert(NativeCapability::ScanCode);
    let bytes = archive_with(16, &manifest);
    let served = entry(&bytes);
    let (mut f, root) = fixture_with(&bytes, served.clone()).await;
    let mut declared = catalog(Some(&served), "0.2.0");
    declared["plugins"][0]["extensions"]["nativeCapabilities"] = json!(["scanCode"]);
    *f.catalog.lock().unwrap() = declared;
    let profile = crate::runtime::extension::host::parse_profile(
        json!({"platform": "web", "nativeAllowlist": ["scanCode"],
               "kitVocabulary": flare_im_plugin_sdk_protocol::ui::engine_vocabulary(),
               "bundleRuntime": {"bridge": 1, "engine": "browser", "engineMajor": 120}}),
        &crate::runtime::extension::host::AppIdentity::default(),
    )
    .unwrap();
    f.api.plugin_host.set(profile);
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let messages =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    f.api = f.api.clone().with_message_state(messages, bus);
    let session = greeted(&f).await;
    let scan = |id| request(id, "host.capability", json!({"name": "scanCode"}));
    let denied = answer(&bridge(&f, &session, scan("without-gesture"), false).await);
    assert_eq!(denied["error"]["code"], "gesture_required");

    for (id, raw, closing) in [
        ("plain", "VISITOR-42", false),
        ("link", "https://scan.example.com/l/secret", false),
        ("late", "VISITOR-43", true),
    ] {
        let api = f.api.clone();
        let session_id = session.clone();
        let envelope = scan(id).to_string();
        let running = tokio::spawn(async move {
            api.plugin_bundle_bridge(json!({
                "sessionId": session_id, "envelope": envelope, "userGesture": true,
            }))
            .await
            .unwrap()
        });
        for (expected, result) in [
            ("consent", json!({"decision": "once"})),
            ("scanCode", json!({"text": raw})),
        ] {
            let (request_id, method) =
                tokio::time::timeout(std::time::Duration::from_secs(3), async {
                    loop {
                        if let Ok(SdkEvent::Plugin(PluginEvent::CapabilityRequest {
                            request_id,
                            method,
                            ..
                        })) = events.recv().await
                        {
                            break (request_id, method);
                        }
                    }
                })
                .await
                .expect("the engine asks the host");
            assert_eq!(method, expected);
            if closing && expected == "scanCode" {
                f.api
                    .plugin_bundle_close(json!({"sessionId": session}))
                    .await
                    .unwrap();
            }
            assert!(
                f.api
                    .plugin_host
                    .capability_host
                    .requests
                    .complete(request_id, result)
            );
        }
        let response = answer(&running.await.unwrap());
        match id {
            "plain" => assert_eq!(response["result"], json!({"format": "qr", "text": raw})),
            "link" => assert_eq!(response["error"]["code"], "unavailable"),
            _ => assert_eq!(response["error"]["code"], "revoked"),
        }
    }
    let _ = std::fs::remove_dir_all(root);
}

/// Withdrawal: Core stops selecting the bundle variant; the next catalog read
/// closes the open page with `lifecycle.revoked` and its bridge answers
/// `revoked`.
#[tokio::test]
async fn a_withdrawn_bundle_closes_its_open_page() {
    use crate::events::{PluginEvent, SdkEvent};
    let bytes = archive(16);
    let (mut f, root) = fixture(&bytes).await;
    let bus = crate::events::EventBus::new();
    let mut events = bus.subscribe();
    let messages: Arc<dyn crate::domain::MessageStore> =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    f.api = f.api.clone().with_message_state(messages, bus);
    let session = greeted(&f).await;
    *f.catalog.lock().unwrap() = catalog(None, "0.2.0");
    f.api.plugin_ui_catalog().await.unwrap();
    let mut closed = None;
    while let Ok(event) = events.try_recv() {
        if let SdkEvent::Plugin(PluginEvent::Bundle {
            session_id,
            envelope,
            close,
        }) = event
            && session_id == session
        {
            closed = Some((envelope, close));
        }
    }
    let (envelope, close) = closed.expect("the host is told to close the page");
    assert_eq!(close.as_deref(), Some("withdrawn"));
    let event: Value = serde_json::from_str(&envelope.unwrap()).unwrap();
    assert_eq!(event["event"], "lifecycle.revoked");
    assert_eq!(event["payload"], json!({"reason": "withdrawn"}));
    let after = answer(
        &bridge(
            &f,
            &session,
            request("q", "ui.toast", json!({"message": "x"})),
            false,
        )
        .await,
    );
    assert_eq!(after["error"]["code"], "revoked");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn catalog_digest_change_revokes_the_old_page_and_verifies_replacement() {
    let old = archive(16);
    let new = archive(32);
    let (f, root, delivery) = fixture_with_delivery(&old, entry(&old)).await;
    let old_session = greeted(&f).await;
    *f.catalog.lock().unwrap() = catalog(Some(&entry(&new)), "0.3.0");
    f.api.plugin_ui_catalog().await.unwrap();
    assert_eq!(
        *delivery.referenced.lock().unwrap(),
        BTreeSet::from([sha256_hex(&new)])
    );
    let stale = bridge(
        &f,
        &old_session,
        request("stale", "ui.toast", json!({"message": "x"})),
        false,
    )
    .await;
    assert_eq!(answer(&stale)["error"]["code"], "revoked");

    let open_request = json!({
        "pluginId": PLUGIN, "contributionId": "example.poll.board",
        "conversation": {"id": "conversation-1", "type": "group"},
        "presentation": "page", "locale": "en", "theme": {"mode": "light", "tokens": {}}
    });
    let missing = f
        .api
        .plugin_bundle_open(open_request.clone())
        .await
        .unwrap_err();
    assert_eq!(
        missing.to_string(),
        crate::runtime::extension::bundle::bundle_error("unavailable").to_string()
    );
    let mut corrupt = new.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    delivery
        .archives
        .lock()
        .unwrap()
        .insert(sha256_hex(&new), corrupt);
    let rejected = f.api.plugin_bundle_open(open_request).await.unwrap_err();
    assert_eq!(
        rejected.to_string(),
        crate::runtime::extension::bundle::bundle_error("rejected").to_string()
    );
    delivery.add(&new);
    let opened = open(&f).await;
    assert!(
        opened["root"]
            .as_str()
            .unwrap()
            .ends_with(&sha256_hex(&new))
    );
    // Rollback may reuse verified bytes that are still in the host cache.
    *f.catalog.lock().unwrap() = catalog(Some(&entry(&old)), "0.2.0");
    let back = open(&f).await;
    assert!(back["root"].as_str().unwrap().ends_with(&sha256_hex(&old)));
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_page_with_an_offered_bundle_says_so_and_a_declarative_one_does_not() {
    let bytes = archive(16);
    let (f, root) = fixture(&bytes).await;
    let page = || {
        f.api.plugin_page(json!({
            "pluginId": PLUGIN, "page": "example.poll.board", "platform": "web", "locale": "en"
        }))
    };
    let offered = page().await.unwrap();
    assert_eq!(offered["available"], true);
    assert_eq!(offered["bundle"], true);
    // Passing the shown page back keeps working with the marker on it.
    assert!(ui_page_split_accepts(offered));
    *f.catalog.lock().unwrap() = catalog(None, "0.2.0");
    f.api.plugin_ui_catalog().await.unwrap();
    let declarative = page().await.unwrap();
    assert_eq!(declarative["available"], true);
    assert!(declarative.get("bundle").is_none());
    let _ = std::fs::remove_dir_all(root);
}

fn ui_page_split_accepts(view: Value) -> bool {
    crate::extension::capability::ui_page::split_previous(view).is_ok()
}

async fn reading_fixture() -> (Fixture, PathBuf) {
    let manifest: BundleManifest = serde_json::from_value(json!({
        "id": "board", "entry": "index.html", "bridge": 1,
        "permissions": ["plugin.http", "media.read", "people.resolve"],
        "operations": ["example.poll.move"],
        "locales": ["en"]
    }))
    .unwrap();
    let mut files = BTreeMap::new();
    files.insert("index.html".to_owned(), b"<!doctype html>".to_vec());
    let bytes = write_archive(&manifest, &files).unwrap();
    let mut approved = entry(&bytes);
    approved.permissions =
        serde_json::from_value(json!(["plugin.http", "media.read", "people.resolve"])).unwrap();
    fixture_with(&bytes, approved).await
}

#[tokio::test]
async fn media_read_answers_only_the_plugins_own_uploads_of_this_viewer() {
    let (f, root) = reading_fixture().await;
    let session = greeted(&f).await;
    let read = |id: &str, file: &str| request(id, "media.read", json!({"fileId": file}));
    // A chat file (or another plugin's upload) whose id the bundle learned.
    let chat = answer(&bridge(&f, &session, read("m1", "file:chat-photo"), false).await);
    assert_eq!(chat["error"]["code"], "not_found", "{chat}");
    f.api
        .plugin_host
        .uploads
        .record("201", "u1", "example.other", "file:theirs", false);
    let theirs = answer(&bridge(&f, &session, read("m2", "file:theirs"), false).await);
    assert_eq!(theirs["error"]["code"], "not_found", "{theirs}");
    // Its own upload passes the ownership check (and, with no media reader
    // in this fixture, is then unavailable rather than not found).
    f.api
        .plugin_host
        .uploads
        .record("201", "u1", PLUGIN, "file:mine", false);
    let mine = answer(&bridge(&f, &session, read("m3", "file:mine"), false).await);
    assert_eq!(mine["error"]["code"], "unavailable", "{mine}");
    let _ = std::fs::remove_dir_all(root);
}

struct Profiles;
#[async_trait::async_trait]
impl crate::domain::UserReader for Profiles {
    async fn get(&self, user_id: &str) -> crate::error::Result<Option<crate::domain::UserProfile>> {
        let mut profile =
            crate::domain::UserProfile::new(user_id).with_nickname(format!("{user_id} nick"));
        profile.alias = format!("{user_id} private remark");
        Ok(Some(profile))
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn people_resolve_never_gives_the_private_remark_or_a_stranger() {
    let (f, root) = reading_fixture().await;
    // One connection: every connection to `sqlite::memory:` is a database of its own.
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::infrastructure::persistence::sqlite::init_schema(&pool)
        .await
        .unwrap();
    let members = Arc::new(
        crate::infrastructure::persistence::sqlite::SqliteConversationParticipantRepo::new(pool),
    );
    use crate::domain::ConversationParticipantStore as _;
    members
        .save_page(
            "conversation-1",
            &[crate::domain::ConversationParticipant {
                user_id: "u_member".into(),
                nickname: "Group name".into(),
                ..Default::default()
            }],
            1,
            true,
        )
        .await
        .unwrap();
    let api = f.api.clone().with_bundle_people(
        Arc::new(Profiles),
        Some(members as Arc<dyn crate::domain::ConversationParticipantStore>),
    );
    let session = {
        let opened = api
            .plugin_bundle_open(json!({
                "pluginId": PLUGIN, "contributionId": "example.poll.board",
                "locale": "en", "theme": {"mode": "light", "tokens": {}}
            }))
            .await
            .unwrap();
        opened["sessionId"].as_str().unwrap().to_owned()
    };
    let hello = api
        .plugin_bundle_bridge(json!({"sessionId": session,
            "envelope": request("h", "host.hello", json!({})).to_string()}))
        .await
        .unwrap();
    assert_eq!(answer(&hello)["result"]["pluginId"], PLUGIN);
    let resolve = |ids: Value| request("p", "people.resolve", json!({"userIds": ids}));
    let reply = api
        .plugin_bundle_bridge(json!({"sessionId": session,
            "envelope": resolve(json!(["u_member", "u_stranger", "u1"])).to_string()}))
        .await
        .unwrap();
    let people = answer(&reply)["result"]["people"].clone();
    // No conversation: people sharing one with the viewer, and the viewer;
    // named by their own nickname, never the viewer's private remark.
    assert_eq!(
        people,
        json!([
            {"userId": "u_member", "displayName": "u_member nick"},
            {"userId": "u1", "displayName": "u1 nick"}
        ]),
        "{reply}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_form_or_card_with_an_offered_bundle_says_so_and_others_do_not() {
    let bytes = archive(16);
    let (f, root) = fixture(&bytes).await;
    let declare = |bundle: bool| {
        let mut card = json!({"kind": "message-content", "id": "example.poll.card",
            "schemaVersion": 1, "requiredPermissions": [],
            "schema": {"title": "Card", "fields": [], "actions": []}});
        if bundle {
            card["bundle"] = json!({"id": "board", "route": "/"});
            card["variant"] = json!("board");
        }
        let mut catalog = f.catalog.lock().unwrap();
        let contributions = catalog["plugins"][0]["extensions"]["contributions"]
            .as_array_mut()
            .unwrap();
        contributions.retain(|c| c["id"] != "example.poll.card");
        contributions.push(card);
    };
    let present = || {
        f.api
            .present_plugin_message(json!({"message": {"pluginId": PLUGIN,
            "contributionId": "example.poll.card", "schemaVersion": 1, "summary": "Card",
            "payload": {}}, "platform": "web", "locale": "en"}))
    };
    declare(true);
    f.api.plugin_ui_catalog().await.unwrap();
    let offered = present().await.unwrap();
    assert_eq!(offered["bundle"], true, "{offered}");
    // A plugin without one: the host draws its document and never asks for a bundle.
    declare(false);
    f.api.plugin_ui_catalog().await.unwrap();
    let declarative = present().await.unwrap();
    assert!(declarative.get("bundle").is_none(), "{declarative}");
    let _ = std::fs::remove_dir_all(root);
}
