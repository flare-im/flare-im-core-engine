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
    BundleDelivery, BundleDeliveryError, BundleLease, DeliveredBundle, PreviousGoodBundle,
};

struct FixtureSlotEntry {
    active_sha256: String,
    active_version: String,
    previous_sha256: Option<String>,
    previous_version: Option<String>,
}

type FixtureSlotMap = BTreeMap<(String, String), FixtureSlotEntry>;

struct FixtureDelivery {
    root: PathBuf,
    archives: Mutex<BTreeMap<String, Vec<u8>>>,
    prefetched: Mutex<BTreeSet<String>>,
    referenced: Mutex<BTreeSet<String>>,
    slots: Mutex<FixtureSlotMap>,
}

impl FixtureDelivery {
    fn add(&self, bytes: &[u8]) {
        self.archives
            .lock()
            .unwrap()
            .insert(sha256_hex(bytes), bytes.to_owned());
    }

    fn unpack_stored(
        &self,
        sha256: &str,
        size: u64,
    ) -> std::result::Result<DeliveredBundle, BundleDeliveryError> {
        use flare_im_plugin_sdk_protocol::bundle::unpack_archive;
        let archives = self.archives.lock().unwrap();
        let bytes = archives
            .get(sha256)
            .ok_or(BundleDeliveryError::Unavailable)?;
        let unpacked =
            unpack_archive(bytes, sha256, size).map_err(|_| BundleDeliveryError::Rejected)?;
        Ok(DeliveredBundle {
            manifest: unpacked.manifest,
            root: self.root.join(sha256),
            files: unpacked.index,
            lease: BundleLease::new(()),
        })
    }
}

#[async_trait::async_trait]
impl BundleDelivery for FixtureDelivery {
    async fn open(
        &self,
        decl: &WebBundleDecl,
    ) -> std::result::Result<DeliveredBundle, BundleDeliveryError> {
        self.unpack_stored(&decl.sha256, decl.size)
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

    fn open_cached(
        &self,
        decl: &WebBundleDecl,
    ) -> Option<std::result::Result<DeliveredBundle, BundleDeliveryError>> {
        if !self.archives.lock().unwrap().contains_key(&decl.sha256) {
            return None;
        }
        Some(self.unpack_stored(&decl.sha256, decl.size))
    }

    fn record_slot_opened(
        &self,
        plugin_id: &str,
        bundle_id: &str,
        plugin_version: &str,
        sha256: &str,
    ) {
        let mut slots = self.slots.lock().unwrap();
        let key = (plugin_id.to_owned(), bundle_id.to_owned());
        match slots.get_mut(&key) {
            Some(slot) if slot.active_sha256 != sha256 => {
                slot.previous_sha256 = Some(std::mem::replace(
                    &mut slot.active_sha256,
                    sha256.to_owned(),
                ));
                slot.previous_version = Some(std::mem::replace(
                    &mut slot.active_version,
                    plugin_version.to_owned(),
                ));
            }
            Some(slot) => {
                slot.active_version = plugin_version.to_owned();
            }
            None => {
                slots.insert(
                    key,
                    FixtureSlotEntry {
                        active_sha256: sha256.to_owned(),
                        active_version: plugin_version.to_owned(),
                        previous_sha256: None,
                        previous_version: None,
                    },
                );
            }
        }
    }

    fn open_previous_good(
        &self,
        plugin_id: &str,
        bundle_id: &str,
        exclude_sha256: &str,
    ) -> Option<PreviousGoodBundle> {
        let (candidate, version) = {
            let slots = self.slots.lock().unwrap();
            let slot = slots.get(&(plugin_id.to_owned(), bundle_id.to_owned()))?;
            if slot.active_sha256 != exclude_sha256 {
                (slot.active_sha256.clone(), slot.active_version.clone())
            } else {
                (
                    slot.previous_sha256.as_ref()?.clone(),
                    slot.previous_version.as_ref()?.clone(),
                )
            }
        };
        let size = self.archives.lock().unwrap().get(&candidate)?.len() as u64;
        let delivered = self.unpack_stored(&candidate, size).ok()?;
        Some(PreviousGoodBundle {
            delivered,
            sha256: candidate,
            plugin_version: version,
        })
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
        slots: Mutex::default(),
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
async fn catalog_digest_change_keeps_old_page_open_and_verifies_replacement() {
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
    // Routine new digest does not forcefully kill the open session.
    let still_open = bridge(
        &f,
        &old_session,
        request("still-open", "ui.toast", json!({"message": "x"})),
        false,
    )
    .await;
    assert_eq!(still_open["host"]["method"], "ui.toast");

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

#[tokio::test]
async fn b05_red_green_1_swr_open_zero_sync_fresh_catalog_and_revokes_on_bg_disable() {
    use crate::events::{EventBus, PluginEvent, SdkEvent};
    use crate::extension::capability::CapabilityDispatchResult;
    use flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;

    let bytes = archive(16);
    let served = entry(&bytes);
    let (mut f, root, _delivery) = fixture_with_delivery(&bytes, served.clone()).await;
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let messages: Arc<dyn crate::domain::MessageStore> =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    f.api = f.api.clone().with_message_state(messages, bus);

    // Seed local catalog projection via initial refresh.
    f.api.refresh_catalog_for_test().await;

    // Intercept the next ui_catalog network call behind a gate so any synchronous
    // fresh_catalog() inside plugin_bundle_open will block and time out.
    let gate = Arc::new(Notify::new());
    let bg_started = Arc::new(Notify::new());
    let network_calls = Arc::new(AtomicUsize::new(0));
    let disabled_catalog = json!({
        "appId": "201",
        "version": 2,
        "validUntilMs": chrono::Utc::now().timestamp_millis() + 600_000,
        "plugins": [],
        "unavailable": [{"pluginId": PLUGIN, "reason": "disabled"}]
    });

    let gate_clone = Arc::clone(&gate);
    let bg_started_clone = Arc::clone(&bg_started);
    let calls_clone = Arc::clone(&network_calls);
    f.api.dispatch_double = Some(Arc::new(move |operation, payload| {
        assert_eq!(operation, UI_CATALOG_OPERATION);
        let gate = Arc::clone(&gate_clone);
        let bg_started = Arc::clone(&bg_started_clone);
        let calls = Arc::clone(&calls_clone);
        let disabled = disabled_catalog.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            bg_started.notify_waiters();
            gate.notified().await;
            Ok(CapabilityDispatchResult {
                success: true,
                data: super::catalog_fixture_response(disabled, &payload["digest"]),
                request_id: "bg-recheck".into(),
                plugin_id: PLUGIN.into(),
                capability_id: UI_CATALOG_OPERATION.into(),
                error: None,
            })
        })
    }));

    // 1) plugin_bundle_open MUST return immediately with 0 synchronous fresh_catalog completion.
    let opened = tokio::time::timeout(Duration::from_millis(300), open(&f))
        .await
        .expect("SWR open must not block on synchronous fresh_catalog()");
    let session_id = opened["sessionId"].as_str().unwrap().to_owned();
    assert_eq!(opened["entry"], "index.html");

    // 2) Wait for background revalidation to start, release gate with disabled catalog,
    //    and verify lifecycle.revoked is emitted immediately.
    if network_calls.load(Ordering::SeqCst) == 0 {
        tokio::time::timeout(Duration::from_secs(2), bg_started.notified())
            .await
            .expect("background fresh_catalog recheck should be triggered");
    }
    gate.notify_waiters();

    let revoked = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(SdkEvent::Plugin(PluginEvent::Bundle {
                session_id: sid,
                envelope: Some(raw),
                close,
            })) = events.recv().await
                && sid == session_id
            {
                let env: Value = serde_json::from_str(&raw).unwrap();
                if env["event"] == "lifecycle.revoked" {
                    break (env, close);
                }
            }
        }
    })
    .await
    .expect("background disable must emit lifecycle.revoked");
    assert_eq!(revoked.0["payload"]["reason"], "disabled");
    assert_eq!(revoked.1.as_deref(), Some("disabled"));
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn b05_red_green_2_routine_new_sha256_emits_bundle_update_ready_without_killing_page() {
    use crate::events::{EventBus, PluginEvent, SdkEvent};
    use std::time::Duration;

    let old = archive(16);
    let new = archive(32);
    let (mut f, root, delivery) = fixture_with_delivery(&old, entry(&old)).await;
    delivery.add(&new);
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let messages: Arc<dyn crate::domain::MessageStore> =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    f.api = f.api.clone().with_message_state(messages, bus);

    let session_id = greeted(&f).await;

    // Publish a routine newer bundle version & sha256.
    let mut next_catalog = catalog(Some(&entry(&new)), "0.3.0");
    next_catalog["version"] = json!(2);
    *f.catalog.lock().unwrap() = next_catalog;
    f.api.plugin_ui_catalog().await.unwrap();

    // Open session MUST stay alive (not revoked with RevokeReason::Replaced).
    let still_alive = bridge(
        &f,
        &session_id,
        request("toast-1", "ui.toast", json!({"message": "still open"})),
        false,
    )
    .await;
    assert_eq!(
        still_alive["host"]["method"], "ui.toast",
        "routine update must not revoke open session: {still_alive}"
    );

    // Wait for background download + bundle.update_ready bridge event.
    let update_env = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(SdkEvent::Plugin(PluginEvent::Bundle {
                session_id: sid,
                envelope: Some(raw),
                close,
            })) = events.recv().await
                && sid == session_id
            {
                let env: Value = serde_json::from_str(&raw).unwrap();
                assert_ne!(
                    env["event"], "lifecycle.revoked",
                    "routine update must never emit lifecycle.revoked"
                );
                assert_ne!(
                    close.as_deref(),
                    Some("replaced"),
                    "routine update must never close page as replaced"
                );
                if env["event"] == "bundle.update_ready" {
                    assert!(close.is_none(), "bundle.update_ready must not close page");
                    break env;
                }
            }
        }
    })
    .await
    .expect("must emit bundle.update_ready after silent download");

    let new_sha = sha256_hex(&new);
    assert_eq!(update_env["bridge"], 1);
    assert_eq!(update_env["type"], "event");
    assert_eq!(update_env["event"], "bundle.update_ready");
    assert_eq!(update_env["payload"]["pluginId"], PLUGIN);
    assert_eq!(update_env["payload"]["bundleId"], "board");
    assert_eq!(update_env["payload"]["version"], "0.3.0");
    assert_eq!(update_env["payload"]["sha256"], new_sha);
    assert_eq!(update_env["payload"]["digest"], format!("sha256:{new_sha}"));
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn b05_red_green_3_catalog_changed_triggers_incremental_prefetch_and_nav_targets_within_caps()
{
    use std::time::Duration;

    let board_v1 = archive(16);
    let board_v2 = archive(24);
    let board_v3 = archive(26);
    let detail_manifest: BundleManifest = serde_json::from_value(json!({
        "id": "detail", "entry": "index.html", "bridge": 1,
        "permissions": ["plugin.http"], "operations": ["example.poll.get"],
        "capabilities": [], "locales": ["en"]
    }))
    .unwrap();
    let detail_v2 = archive_with(28, &detail_manifest);
    let detail_v3 = archive_with(30, &detail_manifest);
    let linked_manifest: BundleManifest = serde_json::from_value(json!({
        "id": "linked-view", "entry": "index.html", "bridge": 1,
        "permissions": [], "operations": [],
        "capabilities": [], "locales": ["en"]
    }))
    .unwrap();
    let linked_v2 = archive_with(32, &linked_manifest);
    let linked_v3 = archive_with(34, &linked_manifest);

    let (f, root, delivery) = fixture_with_delivery(&board_v1, entry(&board_v1)).await;
    delivery.add(&board_v2);
    delivery.add(&detail_v2);
    delivery.add(&linked_v2);
    delivery.add(&board_v3);
    delivery.add(&detail_v3);
    delivery.add(&linked_v3);

    let make_decl = |id: &str, bytes: &[u8]| -> WebBundleDecl {
        let sha = sha256_hex(bytes);
        serde_json::from_value(json!({
            "id": id, "sha256": sha, "size": bytes.len(), "bridge": 1,
            "urls": [format!("https://mirror.example.com/{id}.fwb")],
            "files": format!("https://sandbox.example.com/b/{sha}/"),
            "permissions": ["plugin.http"]
        }))
        .unwrap()
    };

    // Initial v1 catalog with entry.
    let mut cat_v1 = catalog(Some(&make_decl("board", &board_v1)), "0.2.0");
    cat_v1["plugins"][0]["extensions"]["contributions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "kind": "account-entry", "id": "example.poll.entry", "schemaVersion": 1,
            "requiredPermissions": [],
            "schema": {"title": "Board", "fields": [],
                "actions": [{"id": "open", "label": "Open",
                    "target": {"kind": "page", "page": "example.poll.board"}}]}
        }));
    *f.catalog.lock().unwrap() = cat_v1;
    f.api.refresh_catalog_for_test().await;
    delivery.prefetched.lock().unwrap().clear();

    // Publish v2 catalog with new board_v2, same-plugin detail_v2, and navigation_targets linked_v2.
    let mut cat_v2 = catalog(Some(&make_decl("board", &board_v2)), "0.3.0");
    cat_v2["version"] = json!(2);
    cat_v2["plugins"][0]["navigationTargets"] = json!(["example.linked"]);
    cat_v2["plugins"][0]["extensions"]["webBundles"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::to_value(make_decl("detail", &detail_v2)).unwrap());
    cat_v2["plugins"][0]["extensions"]["contributions"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({
                "kind": "account-entry", "id": "example.poll.entry", "schemaVersion": 1,
                "requiredPermissions": [],
                "schema": {"title": "Board", "fields": [],
                    "actions": [{"id": "open", "label": "Open",
                        "target": {"kind": "page", "page": "example.poll.board"}}]}
            }),
            json!({
                "kind": "message-content", "id": "example.poll.card", "schemaVersion": 1,
                "requiredPermissions": [], "variant": "detail",
                "bundle": {"id": "detail", "route": "/"},
                "schema": {"title": "Detail", "fields": [], "actions": []}
            }),
        ]);
    cat_v2["plugins"].as_array_mut().unwrap().push(json!({
        "pluginId": "example.linked", "version": "0.1.0",
        "manifestDigest": format!("sha256:{}", "c".repeat(64)), "grantRevision": 1,
        "extensions": {
            "platforms": ["web"],
            "contributions": [{
                "kind": "page", "id": "example.linked.view", "schemaVersion": 1,
                "requiredPermissions": [], "variant": "linked",
                "bundle": {"id": "linked-view", "route": "/"},
                "schema": {"title": "Linked", "fields": [], "actions": []}
            }],
            "webBundles": [make_decl("linked-view", &linked_v2)]
        },
        "operations": []
    }));
    *f.catalog.lock().unwrap() = cat_v2.clone();
    // P2-2: default network state is conservative (unmetered == false), so CatalogChanged
    // must NOT silently download on an unconfirmed/metered network.
    assert!(
        !f.api
            .plugin_host
            .bundles
            .choices
            .allows_background_prefetch()
    );
    f.api.refresh_catalog_for_test().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        delivery.prefetched.lock().unwrap().is_empty(),
        "must not prefetch before network is confirmed unmetered"
    );

    // Once network is confirmed unmetered, CatalogChanged with new sha256 triggers incremental prefetch.
    f.api.plugin_host.bundles.choices.set_unmetered(true);
    let mut cat_v3 = cat_v2;
    cat_v3["version"] = json!(3);
    cat_v3["plugins"][0]["version"] = json!("0.4.0");
    cat_v3["plugins"][0]["extensions"]["webBundles"] = json!([
        make_decl("board", &board_v3),
        make_decl("detail", &detail_v3)
    ]);
    cat_v3["plugins"][1]["version"] = json!("0.2.0");
    cat_v3["plugins"][1]["extensions"]["webBundles"] =
        json!([make_decl("linked-view", &linked_v3)]);
    *f.catalog.lock().unwrap() = cat_v3;
    f.api.refresh_catalog_for_test().await;

    let expected: BTreeSet<String> = [
        sha256_hex(&board_v3),
        sha256_hex(&detail_v3),
        sha256_hex(&linked_v3),
    ]
    .into();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if expected.is_subset(&delivery.prefetched.lock().unwrap()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect(
        "CatalogChanged must trigger incremental prefetch for entry + detail + navigation_targets",
    );

    // Verify caps (<= 8 bundles and <= 16 MiB total).
    let mut big_plugins = Vec::new();
    for idx in 0..10u8 {
        let sha = format!("{:02x}", idx + 1).repeat(32);
        big_plugins.push(json!({
            "pluginId": format!("example.p{idx}"), "version": "1.0.0",
            "manifestDigest": format!("sha256:{}", "d".repeat(64)), "grantRevision": 1,
            "extensions": {
                "platforms": ["web"],
                "contributions": [
                    {"kind": "page", "id": format!("example.p{idx}.page"), "schemaVersion": 1,
                     "requiredPermissions": [], "variant": "v",
                     "bundle": {"id": "b", "route": "/"},
                     "schema": {"title": "P", "fields": [], "actions": []}},
                    {"kind": "account-entry", "id": format!("example.p{idx}.entry"), "schemaVersion": 1,
                     "requiredPermissions": [],
                     "schema": {"title": "P", "fields": [],
                         "actions": [{"id": "open", "label": "Open",
                             "target": {"kind": "page", "page": format!("example.p{idx}.page")}}]}}
                ],
                "webBundles": [{
                    "id": "b", "sha256": sha, "size": 3 * 1024 * 1024, "bridge": 1,
                    "urls": ["https://mirror.example.com/b.fwb"]
                }]
            },
            "operations": []
        }));
    }
    let big_catalog: flare_im_plugin_sdk_protocol::ui::UiCatalog = serde_json::from_value(json!({
        "appId": "201", "version": 3, "validUntilMs": 1,
        "plugins": big_plugins, "unavailable": []
    }))
    .unwrap();
    let capped = crate::extension::capability::bundle::events::prefetch_candidates(&big_catalog);
    let total_bytes: u64 = capped.iter().map(|(_, d)| d.size).sum();
    assert!(
        capped.len() <= 8,
        "capped to <= 8 bundles, got {}",
        capped.len()
    );
    assert!(
        total_bytes <= 16 * 1024 * 1024,
        "capped to <= 16 MiB, got {total_bytes}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn previous_good_bundle_opens_instantly_while_new_version_downloads_in_background() {
    use crate::events::{EventBus, PluginEvent, SdkEvent};
    use std::time::Duration;

    let old = archive(16);
    let new = archive(32);
    let (mut f, root, delivery) = fixture_with_delivery(&old, entry(&old)).await;
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let messages: Arc<dyn crate::domain::MessageStore> =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    f.api = f.api.clone().with_message_state(messages, bus);

    // First open records `old` in the slot.
    f.api.refresh_catalog_for_test().await;
    let first = open(&f).await;
    let first_sid = first["sessionId"].as_str().unwrap().to_owned();
    f.api
        .plugin_bundle_close(json!({"sessionId": first_sid}))
        .await
        .unwrap();

    // Update catalog to `new` while `new` is NOT in delivery cache yet.
    let mut next_cat = catalog(Some(&entry(&new)), "0.3.0");
    next_cat["version"] = json!(2);
    *f.catalog.lock().unwrap() = next_cat;
    f.api.refresh_catalog_for_test().await;

    // Opening now must immediately serve `old` from previous_good slot with its ACTUAL old version!
    let instant = open(&f).await;
    assert!(
        instant["root"]
            .as_str()
            .unwrap()
            .ends_with(&sha256_hex(&old)),
        "expected instant open of previous good bundle, got {}",
        instant["root"]
    );
    assert_eq!(
        instant["hello"]["version"], "0.2.0",
        "previous_good hello.version must reflect the actual verified old bundle version"
    );
    let sid = instant["sessionId"].as_str().unwrap().to_owned();

    // Make `new` available and reconcile: background download completes and emits bundle.update_ready.
    delivery.add(&new);
    f.api.plugin_ui_catalog().await.unwrap();
    let update_env = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(SdkEvent::Plugin(PluginEvent::Bundle {
                session_id,
                envelope: Some(raw),
                close: None,
            })) = events.recv().await
                && session_id == sid
            {
                let env: Value = serde_json::from_str(&raw).unwrap();
                if env["event"] == "bundle.update_ready" {
                    break env;
                }
            }
        }
    })
    .await
    .expect("must announce bundle.update_ready once new bundle finishes downloading");
    assert_eq!(update_env["payload"]["sha256"], sha256_hex(&new));
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn p1_1_previous_good_and_mismatched_digest_sessions_are_rejected_for_sensitive_ops() {
    use crate::events::{ConnectionPhase, ConnectionStatus, EventBus};
    use flare_im_plugin_sdk_protocol::ui::NativeCapability;

    const SEALED_OP: &str = "example.poll.seal";
    const CHALLENGE_OP: &str = "example.poll.challenge";
    const COMPLETE_OP: &str = "example.poll.finish";

    let mut manifest = bundle_json();
    manifest.operations.insert(SEALED_OP.into());
    manifest
        .capabilities
        .insert(NativeCapability::Reauthenticate);
    let old = archive_with(16, &manifest);
    let new = archive_with(32, &manifest);

    let (mut f, root, delivery) = fixture_with_delivery(&old, entry(&old)).await;
    let mut profile = f.api.plugin_host.profile().unwrap();
    profile.native_allowlist.insert("reauthenticate".into());
    profile
        .sealed_kinds
        .insert(flare_im_plugin_sdk_protocol::manifest::SealedKind::Pin);
    f.api.plugin_host.set(profile);
    let bus = EventBus::new();
    let messages: Arc<dyn crate::domain::MessageStore> =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    f.api = f.api.clone().with_message_state(messages, bus);
    let mut status = ConnectionStatus::idle(false);
    status.phase = ConnectionPhase::Online;
    f.api.link_status = Some(Arc::new(arc_swap::ArcSwap::from_pointee(status)));

    let sensitive_catalog = |bytes: &[u8], version: &str, cat_ver: u64| {
        let mut c = catalog(Some(&entry(bytes)), version);
        c["version"] = json!(cat_ver);
        let plugin = &mut c["plugins"][0];
        plugin["extensions"]["nativeCapabilities"] = json!(["reauthenticate"]);
        plugin["operations"] = json!([
            "example.poll.get",
            "example.poll.move",
            SEALED_OP,
            CHALLENGE_OP,
            COMPLETE_OP
        ]);
        plugin["transientOperations"] = json!([CHALLENGE_OP, COMPLETE_OP]);
        plugin["sealedOperations"] = json!({
            SEALED_OP: {
                "field": "pin",
                "kind": "pin",
                "prompt": "Enter PIN",
                "promptI18n": {"en": "Enter PIN"}
            }
        });
        c
    };

    // Seed v0.2.0 and open once so slot records (old_sha256, "0.2.0").
    *f.catalog.lock().unwrap() = sensitive_catalog(&old, "0.2.0", 1);
    f.api.refresh_catalog_for_test().await;
    let first = open(&f).await;
    assert_eq!(first["hello"]["version"], "0.2.0");
    f.api
        .plugin_bundle_close(json!({"sessionId": first["sessionId"]}))
        .await
        .unwrap();

    // Case A: Catalog advances to v0.3.0 with `new` not yet cached; open falls back to `old`.
    *f.catalog.lock().unwrap() = sensitive_catalog(&new, "0.3.0", 2);
    f.api.refresh_catalog_for_test().await;
    let fallback_opened = open(&f).await;
    let fallback_sid = fallback_opened["sessionId"].as_str().unwrap().to_owned();
    assert_eq!(
        fallback_opened["hello"]["version"], "0.2.0",
        "fallback hello.version must reflect actual old bundle"
    );
    let hello = answer(
        &bridge(
            &f,
            &fallback_sid,
            request("h1", "host.hello", json!({})),
            false,
        )
        .await,
    );
    assert_eq!(hello["result"]["version"], "0.2.0");

    let sealed_req = |id: &str| {
        request(
            id,
            "sealed.run",
            json!({
                "operation": SEALED_OP,
                "commandId": format!("cmd-{id}"),
                "input": {}
            }),
        )
    };
    let reauth_req = |id: &str| {
        request(
            id,
            "host.capability",
            json!({
                "name": "reauthenticate",
                "params": {
                    "action": "change",
                    "challengeOperation": CHALLENGE_OP,
                    "completeOperation": COMPLETE_OP,
                    "expectedRevision": "1",
                    "purpose": "verify"
                }
            }),
        )
    };

    // Both sealed.run and reauthenticate MUST fail closed with permission_denied on previous_good.
    let sealed_denied = answer(&bridge(&f, &fallback_sid, sealed_req("s1"), true).await);
    assert_eq!(
        sealed_denied["error"]["code"], "permission_denied",
        "{sealed_denied}"
    );
    let reauth_denied = answer(&bridge(&f, &fallback_sid, reauth_req("r1"), true).await);
    assert_eq!(
        reauth_denied["error"]["code"], "permission_denied",
        "{reauth_denied}"
    );

    // Case B: Same plugin version "0.2.0" but different sha256 (`new`) in fresh catalog.
    // Even though version matches, sha256 provenance mismatch MUST reject both sensitive ops.
    *f.catalog.lock().unwrap() = sensitive_catalog(&new, "0.2.0", 3);
    let sealed_sha_denied = answer(&bridge(&f, &fallback_sid, sealed_req("s2"), true).await);
    assert_eq!(
        sealed_sha_denied["error"]["code"], "permission_denied",
        "mismatched sha256 under same plugin version must be rejected: {sealed_sha_denied}"
    );
    let reauth_sha_denied = answer(&bridge(&f, &fallback_sid, reauth_req("r2"), true).await);
    assert_eq!(
        reauth_sha_denied["error"]["code"], "permission_denied",
        "mismatched sha256 under same plugin version must be rejected: {reauth_sha_denied}"
    );

    // Case C: Once `new` is cached and opened freshly, provenance matches catalog (0.3.0 + new_sha)
    // and sealed.run passes the provenance gate to ask the host for the sealed secret.
    let mut host_events = f.api.bus.as_ref().unwrap().subscribe();
    delivery.add(&new);
    *f.catalog.lock().unwrap() = sensitive_catalog(&new, "0.3.0", 4);
    f.api.refresh_catalog_for_test().await;
    let fresh_opened = open(&f).await;
    assert_eq!(fresh_opened["hello"]["version"], "0.3.0");
    let fresh_sid = fresh_opened["sessionId"].as_str().unwrap().to_owned();
    assert!(
        f.api
            .plugin_host
            .bundles
            .sessions
            .with(&fresh_sid, |s| {
                s.context.plugin_version == "0.3.0" && s.context.sha256 == sha256_hex(&new)
            })
            .unwrap()
    );
    bridge(
        &f,
        &fresh_sid,
        request("h2", "host.hello", json!({})),
        false,
    )
    .await;
    let api_clone = f.api.clone();
    let sid_clone = fresh_sid.clone();
    let sealed_call = tokio::spawn(async move {
        api_clone
            .plugin_bundle_bridge(json!({
                "sessionId": sid_clone,
                "envelope": sealed_req("s3").to_string(),
                "userGesture": true
            }))
            .await
            .unwrap()
    });
    let prompt_req = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(crate::events::SdkEvent::Plugin(
                crate::events::PluginEvent::CapabilityRequest {
                    request_id, method, ..
                },
            )) = host_events.recv().await
                && method == "collectSealed"
            {
                break request_id;
            }
        }
    })
    .await
    .expect("matching version+sha256 session must pass provenance gate and reach collectSealed");
    assert!(
        f.api
            .plugin_host
            .capability_host
            .requests
            .complete(prompt_req, json!({"cancelled": true}))
    );
    let cancelled = answer(&sealed_call.await.unwrap());
    assert_eq!(cancelled["error"]["code"], "cancelled");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn p2_1_and_p2_3_stale_update_cannot_regress_and_resume_reconciles_open_sessions() {
    use crate::events::{EventBus, PluginEvent, SdkEvent};
    use std::time::Duration;

    let bytes = archive(16);
    let (mut f, root, _delivery) = fixture_with_delivery(&bytes, entry(&bytes)).await;
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let messages: Arc<dyn crate::domain::MessageStore> =
        Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    f.api = f.api.clone().with_message_state(messages, bus);

    f.api.refresh_catalog_for_test().await;
    let sid = greeted(&f).await;

    // P2-1: v2 download started, then superseded by v3; v3 finishes, late v2 completion is dropped.
    let v2_sha = "22".repeat(32);
    let v3_sha = "33".repeat(32);
    f.api
        .plugin_host
        .bundles
        .sessions
        .with(&sid, |session| {
            assert!(session.begin_update_download(&v2_sha));
            assert!(session.begin_update_download(&v3_sha));
            assert!(session.finish_update_ready(&v3_sha));
            assert!(
                !session.finish_update_ready(&v2_sha),
                "stale superseded download must not emit or regress notified digest"
            );
            assert!(
                !session.begin_update_download(&v3_sha),
                "v3 must remain recorded as already notified"
            );
        })
        .unwrap();

    // P2-3: LinkUp::Resumed / refresh_catalog_on_connection with a fresh catalog that disables
    // the plugin must immediately reconcile and emit lifecycle.revoked.
    *f.catalog.lock().unwrap() = json!({
        "appId": "201",
        "version": 2,
        "validUntilMs": chrono::Utc::now().timestamp_millis() + 600_000,
        "plugins": [],
        "unavailable": [{"pluginId": PLUGIN, "reason": "disabled"}]
    });
    f.api.refresh_catalog_for_test().await;

    let revoked = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(SdkEvent::Plugin(PluginEvent::Bundle {
                session_id,
                envelope: Some(raw),
                close,
            })) = events.recv().await
                && session_id == sid
            {
                let env: Value = serde_json::from_str(&raw).unwrap();
                if env["event"] == "lifecycle.revoked" {
                    break (env, close);
                }
            }
        }
    })
    .await
    .expect("forced/resumed catalog refresh must reconcile open bundle sessions");
    assert_eq!(revoked.0["payload"]["reason"], "disabled");
    assert_eq!(revoked.1.as_deref(), Some("disabled"));
    let _ = std::fs::remove_dir_all(root);
}
