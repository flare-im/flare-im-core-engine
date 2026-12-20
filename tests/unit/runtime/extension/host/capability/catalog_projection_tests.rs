use super::super::catalog_fixture_response;
use super::*;
use crate::error::{CoreSdkError, ErrorCode};
use crate::events::{EventBus, EventReceiver, PLUGIN_CATALOG_TOPIC};
use crate::extension::capability::CapabilityDispatchResult;
use crate::extension::records::RecordScope;
use crate::infrastructure::persistence::in_memory_empty_im_provider;
use crate::infrastructure::transport::http::http_client::HttpRequestContext;
use crate::runtime::AppNoticePort;
use crate::runtime::extension::host::capability::AppNotices;
use flare_im_plugin_sdk_protocol::{manifest::ClientPlatform, ui::UI_CATALOG_OPERATION};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::{RwLock, mpsc, oneshot};

const WAIT: Duration = Duration::from_secs(5);
const USER: &str = "reader";
const STATUS: &str = "example.tools.status";

impl CapabilityApi {
    pub(in crate::runtime::extension::host::capability) async fn refresh_catalog_for_test(&self) {
        let user = self.session_guard.capture_user().await.unwrap().unwrap();
        self.refresh_catalog_on_connection(&user);
        self.wait_for_catalog_refresh_for_test().await;
    }

    async fn wait_for_catalog_refresh_for_test(&self) {
        tokio::time::timeout(WAIT, async {
            while self.projection().running {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("catalog refresh settled");
    }
}

fn raw_catalog() -> Value {
    json!({
        "appId": "app", "version": 23, "validUntilMs": 1,
        "plugins": [{
            "pluginId": "example.tools", "version": "1.0.0", "manifestDigest": "digest",
            "grantRevision": 1, "operations": [STATUS, "example.tools.scan"],
            "queryOperations": ["example.tools.scan"],
            "extensions": {"platforms": ["web"], "contributions": [
                {"kind": "composer-action", "id": "tools.compose", "schemaVersion": 1,
                    "requiredPermissions": [], "schema": {"title": "Compose"}},
                {"kind": "page", "id": "tools.page", "schemaVersion": 1,
                    "requiredPermissions": [], "schema": {"title": "Tools"}},
                {"kind": "account-entry", "id": "tools.entry", "schemaVersion": 1, "requiredPermissions": [],
                    "schema": {"title": "Tools", "actions": [{"id": "open", "label": "Open",
                        "target": {"kind": "page", "page": "tools.page"}}]}},
                {"kind": "scan-handler", "id": "tools.scan", "schemaVersion": 1,
                    "requiredPermissions": [], "schema": {"title": "Tools"},
                    "scan": {"routeKey": "tools", "resolve": "example.tools.scan",
                        "pages": ["tools.page"], "sources": ["camera"]}}
            ]}
        }]
    })
}

fn user_api(user: Arc<RwLock<String>>, bus: EventBus) -> CapabilityApi {
    let mut api = CapabilityApi::new(
        "http://127.0.0.1:1",
        user,
        "app",
        Arc::new(HttpRequestContext::new()),
    );
    api.bus = Some(bus);
    api
}

struct Call {
    operation: String,
    payload: Value,
    reply: oneshot::Sender<crate::error::Result<CapabilityDispatchResult>>,
}

impl Call {
    fn answer(self, data: Value) {
        self.reply
            .send(Ok(CapabilityDispatchResult {
                success: true,
                data: if self.operation == UI_CATALOG_OPERATION {
                    catalog_fixture_response(data, &self.payload["digest"])
                } else {
                    data
                },
                request_id: "request".into(),
                plugin_id: "example.tools".into(),
                capability_id: self.operation,
                error: None,
            }))
            .unwrap();
    }
}

struct Fixture {
    api: CapabilityApi,
    bus: EventBus,
    events: EventReceiver,
    calls: mpsc::Receiver<Call>,
}

impl Fixture {
    fn new() -> Self {
        let bus = EventBus::new();
        let events = bus.subscribe();
        let mut api = user_api(Arc::new(RwLock::new(USER.into())), bus.clone());
        let (send, calls) = mpsc::channel(8);
        api.dispatch_double = Some(Arc::new(move |operation, payload| {
            let (reply, response) = oneshot::channel();
            send.try_send(Call {
                operation: operation.into(),
                payload,
                reply,
            })
            .unwrap();
            Box::pin(async { response.await.expect("dispatch reply") })
        }));
        Self {
            api,
            bus,
            events,
            calls,
        }
    }

    async fn recv_call(&mut self, operation: &str) -> Call {
        let call = tokio::time::timeout(WAIT, self.calls.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(call.operation, operation);
        call
    }

    async fn event(&mut self, version: &str) {
        let event = tokio::time::timeout(WAIT, self.events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(event, SdkEvent::Plugin(PluginEvent::CatalogChanged { version: value }) if value == version)
        );
    }

    async fn composer_titles(&self) -> Vec<String> {
        self.api
            .composer_actions(ClientPlatform::Web, "en")
            .await
            .unwrap()
            .into_iter()
            .map(|action| action.title)
            .collect()
    }
}

#[tokio::test]
async fn all_listings_read_the_expired_local_projection_without_dispatch() {
    let backend = in_memory_empty_im_provider().extension_records.unwrap();
    CatalogRecords::new(backend.clone(), "app".into())
        .save(USER, &CatalogRecord::new(raw_catalog(), now_millis()))
        .await
        .unwrap();
    let mut api = user_api(Arc::new(RwLock::new(USER.into())), EventBus::new())
        .with_catalog_records(Some(backend))
        .with_plugin_host_profile(json!({
            "platform": "web",
            "kitVocabulary": flare_im_plugin_sdk_protocol::ui::engine_vocabulary(),
        }))
        .unwrap();
    api.dispatch_double = Some(Arc::new(|operation, _| {
        panic!("listing dispatched {operation}")
    }));
    api.load_catalog_projection(USER).await;
    let request = json!({"platform": "web"});
    assert_eq!(
        api.plugin_composer_actions(request.clone()).await.unwrap()["actions"][0]["title"],
        "Compose"
    );
    assert_eq!(
        api.plugin_account_entries(request.clone()).await.unwrap()["entries"][0]["page"],
        "tools.page"
    );
    assert_eq!(
        api.plugin_scan_handlers(request).await.unwrap()["handlers"][0]["routeKey"],
        "tools"
    );
    assert!(!api.projection().running);
}

#[tokio::test]
async fn first_read_returns_empty_while_one_refresh_runs_and_publishes_the_projection_version() {
    let mut fixture = Fixture::new();
    assert!(fixture.composer_titles().await.is_empty());
    let pending = fixture.recv_call(UI_CATALOG_OPERATION).await;
    for _ in 0..3 {
        assert!(fixture.composer_titles().await.is_empty());
    }
    assert!(fixture.calls.try_recv().is_err());
    assert!(fixture.events.try_recv().is_err());
    let api = fixture.api.clone();
    let account = || api.account_entries(ClientPlatform::Ios, "en");
    assert!(
        account().await.unwrap().is_none(),
        "no local catalog yet is told apart from an empty one"
    );
    pending.answer(raw_catalog());
    fixture.event("23").await;
    assert_eq!(fixture.composer_titles().await, ["Compose"]);
    assert!(account().await.unwrap().is_some());
    fixture.api.wait_for_catalog_refresh_for_test().await;
    assert!(
        fixture.calls.try_recv().is_err(),
        "reads shared one background refresh"
    );
}

#[tokio::test]
async fn a_host_request_for_the_raw_catalog_still_dispatches() {
    let mut fixture = Fixture::new();
    let mut local = raw_catalog();
    local["version"] = json!(22);
    assert!(fixture.composer_titles().await.is_empty());
    fixture.recv_call(UI_CATALOG_OPERATION).await.answer(local);
    fixture.event("22").await;

    let api = fixture.api.clone();
    let host_read = tokio::spawn(async move { api.plugin_ui_catalog().await.unwrap() });
    let mut fresh = raw_catalog();
    fresh["validUntilMs"] = json!(now_millis() + 30_000);
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(fresh.clone());
    assert_eq!(
        tokio::time::timeout(WAIT, host_read)
            .await
            .unwrap()
            .unwrap(),
        fresh
    );
    assert_eq!(
        fixture
            .api
            .projection()
            .snapshot
            .as_ref()
            .unwrap()
            .catalog
            .version,
        22
    );
    assert!(fixture.events.try_recv().is_err());
}

#[tokio::test]
async fn the_raw_row_survives_reopening_and_stays_in_its_account() {
    let backend = in_memory_empty_im_provider().extension_records.unwrap();
    let mut fixture = Fixture::new();
    fixture.api = fixture.api.with_catalog_records(Some(backend.clone()));
    let mut raw = raw_catalog();
    raw["futureField"] = json!({"kept": true});
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(raw.clone());
    fixture.api.wait_for_catalog_refresh_for_test().await;
    let scope = RecordScope {
        app: "app".into(),
        user: USER.into(),
        namespace: "flare.plugin".into(),
        partition: "catalog".into(),
    };
    let fields = backend
        .get(&scope, "ui")
        .await
        .unwrap()
        .unwrap()
        .fields
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(fields["raw"].as_str().unwrap()).unwrap(),
        raw
    );
    assert!(fields["read_at_ms"].as_u64().unwrap() > 0);
    assert_eq!(fields["digest"].as_str().unwrap().len(), 64);
    fixture.api.drop_catalog_projection();
    assert!(fixture.api.projection().snapshot.is_none());

    let mut reopened = Fixture::new();
    reopened.api = reopened.api.with_catalog_records(Some(backend.clone()));
    reopened.api.load_catalog_projection(USER).await;
    assert_eq!(reopened.composer_titles().await, ["Compose"]);
    assert!(reopened.calls.try_recv().is_err());
    let other = user_api(Arc::new(RwLock::new("other".into())), EventBus::new())
        .with_catalog_records(Some(backend));
    other.load_catalog_projection("other").await;
    assert!(other.projection().snapshot.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_notice_invalidates_immediately_and_refreshes_without_emitting_for_a_lease_renewal() {
    let mut fixture = Fixture::new();
    let backend = in_memory_empty_im_provider().extension_records.unwrap();
    fixture.api = fixture.api.with_catalog_records(Some(backend.clone()));
    let raw = raw_catalog();
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(raw.clone());
    fixture.event("23").await;
    fixture.api.wait_for_catalog_refresh_for_test().await;
    fixture.api.projection().checked_at_ms = Some(1);

    let notices = AppNotices::with_jitter(fixture.api.clone(), fixture.bus.clone(), |_| 1_500);
    let generation = fixture.api.catalog_flight.generation();
    for version in [7, 8] {
        notices.notice(flare_im_core_protocol::common::AppNotice {
            topic: PLUGIN_CATALOG_TOPIC.into(),
            version,
            spread_ms: 3_000,
            app_wide: false,
        });
    }
    assert!(fixture.api.catalog_flight.generation() > generation);
    tokio::time::sleep(Duration::from_millis(1_400)).await;
    assert!(fixture.calls.try_recv().is_err());
    assert!(fixture.events.try_recv().is_err());
    let mut renewed = raw.clone();
    renewed["version"] = json!(24);
    renewed["validUntilMs"] = json!(2);
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(renewed);
    fixture.api.wait_for_catalog_refresh_for_test().await;
    assert!(fixture.api.projection().checked_at_ms.unwrap() > 1);
    assert!(fixture.events.try_recv().is_err());
    assert!(fixture.calls.try_recv().is_err());
    let stored = CatalogRecords::new(backend, "app".into())
        .load(USER)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.raw, raw, "lease renewals keep the stored row");
}

#[tokio::test]
async fn a_stale_projection_serves_local_data_through_a_failure_and_refreshes_on_connection() {
    let mut fixture = Fixture::new();
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(raw_catalog());
    fixture.event("23").await;
    fixture.api.wait_for_catalog_refresh_for_test().await;

    fixture.api.projection().checked_at_ms = Some(now_millis() - CATALOG_RECHECK_MS - 1);
    assert_eq!(fixture.composer_titles().await, ["Compose"]);
    let offline = fixture.recv_call(UI_CATALOG_OPERATION).await;
    fixture.api.refresh_catalog_on_connection(USER);
    assert!(
        fixture.calls.try_recv().is_err(),
        "the reconnect waits for the in-flight check"
    );
    offline
        .reply
        .send(Err(CoreSdkError::system("offline")))
        .unwrap();
    assert!(fixture.events.try_recv().is_err());

    let pending = fixture.recv_call(UI_CATALOG_OPERATION).await;
    assert_eq!(fixture.composer_titles().await, ["Compose"]);
    let mut changed = raw_catalog();
    changed["version"] = json!(24);
    changed["plugins"][0]["extensions"]["contributions"][0]["schema"]["title"] = json!("Start");
    pending.answer(changed);
    fixture.event("24").await;
    assert_eq!(fixture.composer_titles().await, ["Start"]);
}

#[tokio::test]
async fn availability_reuses_old_answers_and_signals_visibility_changes() {
    let mut fixture = Fixture::new();
    let mut catalog = raw_catalog();
    catalog["plugins"][0]["extensions"]["contributions"][0]["availability"] = json!({
        "operation": STATUS, "path": "/enabled"
    });
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(catalog);
    fixture.event("23").await;
    assert!(fixture.composer_titles().await.is_empty());
    let pending = fixture.recv_call(STATUS).await;
    assert!(fixture.composer_titles().await.is_empty());
    pending.answer(json!({"enabled": true}));
    fixture.event("23").await;
    assert_eq!(fixture.composer_titles().await, ["Compose"]);

    fixture.api.age_composer_availability_for_test(USER);
    assert_eq!(fixture.composer_titles().await, ["Compose"]);
    let pending = fixture.recv_call(STATUS).await;
    assert_eq!(fixture.composer_titles().await, ["Compose"]);
    pending.answer(json!({"enabled": false}));
    fixture.event("23").await;
    assert!(fixture.composer_titles().await.is_empty());
    assert!(fixture.calls.try_recv().is_err());
}

#[tokio::test]
async fn a_lease_renewal_keeps_the_availability_answers() {
    let mut fixture = Fixture::new();
    let mut raw = raw_catalog();
    raw["plugins"][0]["extensions"]["contributions"][0]["availability"] = json!({
        "operation": STATUS, "path": "/enabled"
    });
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(raw.clone());
    fixture.event("23").await;
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(STATUS)
        .await
        .answer(json!({"enabled": true}));
    fixture.event("23").await;
    assert_eq!(fixture.composer_titles().await, ["Compose"]);

    // What the control plane sends every ten seconds for an app with a financial route.
    raw["version"] = json!(24);
    raw["validUntilMs"] = json!(2);
    fixture.api.refresh_catalog_on_connection(USER);
    fixture.recv_call(UI_CATALOG_OPERATION).await.answer(raw);
    fixture.api.wait_for_catalog_refresh_for_test().await;
    assert!(
        fixture.events.try_recv().is_err(),
        "a renewal is not a catalog change"
    );
    assert_eq!(fixture.composer_titles().await, ["Compose"]);
    assert!(
        fixture.calls.try_recv().is_err(),
        "the answer is still fresh"
    );
}

#[tokio::test]
async fn a_catalog_change_drops_answers_and_a_retired_session_cannot_repopulate_the_projection() {
    let mut fixture = Fixture::new();
    let mut raw = raw_catalog();
    raw["plugins"][0]["extensions"]["contributions"][0]["availability"] = json!({
        "operation": STATUS, "path": "/enabled"
    });
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(raw.clone());
    fixture.event("23").await;
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(STATUS)
        .await
        .answer(json!({"enabled": true}));
    fixture.event("23").await;
    assert_eq!(fixture.composer_titles().await, ["Compose"]);

    raw["version"] = json!(24);
    raw["plugins"][0]["grantRevision"] = json!(2);
    fixture.api.refresh_catalog_on_connection(USER);
    fixture.recv_call(UI_CATALOG_OPERATION).await.answer(raw);
    fixture.event("24").await;
    assert!(
        fixture.composer_titles().await.is_empty(),
        "new projection needs its own answer"
    );
    let old_answer = fixture.recv_call(STATUS).await;

    fixture.api.refresh_catalog_on_connection(USER);
    let old_catalog = fixture.recv_call(UI_CATALOG_OPERATION).await;
    fixture.api.drop_catalog_projection();
    old_catalog.answer(raw_catalog());
    old_answer.answer(json!({"enabled": true}));
    fixture.api.wait_for_catalog_refresh_for_test().await;
    assert!(fixture.api.projection().snapshot.is_none());
    assert!(fixture.events.try_recv().is_err());

    let signed_out = user_api(Arc::new(RwLock::new(String::new())), EventBus::new());
    assert_eq!(
        signed_out
            .composer_actions(ClientPlatform::Web, "en")
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
}

#[tokio::test]
async fn out_of_order_older_catalog_version_is_dropped_and_resume_refreshes_past_60s() {
    let mut fixture = Fixture::new();
    assert!(fixture.composer_titles().await.is_empty());
    fixture
        .recv_call(UI_CATALOG_OPERATION)
        .await
        .answer(raw_catalog());
    fixture.event("23").await;
    fixture.api.wait_for_catalog_refresh_for_test().await;

    // Simulate an out-of-order response with version 22 < 23: must be ignored.
    let mut older = raw_catalog();
    older["version"] = json!(22);
    older["plugins"][0]["extensions"]["contributions"][0]["schema"]["title"] = json!("Stale");
    fixture.api.refresh_catalog_on_connection(USER);
    fixture.recv_call(UI_CATALOG_OPERATION).await.answer(older);
    fixture.api.wait_for_catalog_refresh_for_test().await;
    assert_eq!(
        fixture
            .api
            .projection()
            .snapshot
            .as_ref()
            .unwrap()
            .catalog
            .version,
        23
    );
    assert_eq!(fixture.composer_titles().await, ["Compose"]);
    assert!(fixture.events.try_recv().is_err());

    // LinkUp::Resumed within 60s must not trigger a catalog refresh.
    fixture.api.projection().checked_at_ms = Some(now_millis() - 30_000);
    fixture.api.refresh_catalog_on_resume(USER);
    assert!(fixture.calls.try_recv().is_err());

    // LinkUp::Resumed past 60s triggers non-blocking IfStale refresh.
    fixture.api.projection().checked_at_ms = Some(now_millis() - CATALOG_RESUME_STALE_MS - 1_000);
    fixture.api.refresh_catalog_on_resume(USER);
    let mut newer = raw_catalog();
    newer["version"] = json!(24);
    newer["plugins"][0]["extensions"]["contributions"][0]["schema"]["title"] = json!("Resumed");
    fixture.recv_call(UI_CATALOG_OPERATION).await.answer(newer);
    fixture.event("24").await;
    assert_eq!(fixture.composer_titles().await, ["Resumed"]);
}
