use super::*;
use flare_im_plugin_sdk_protocol::{
    PluginManifest,
    ui::{ClientPlugin, NativeCapability, UiActionTarget, UiCatalog},
};
use serde_json::json;
use std::sync::{
    Mutex as SyncMutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

struct Fixture {
    api: CapabilityApi,
    catalog: Arc<SyncMutex<UiCatalog>>,
    calls: Arc<SyncMutex<Vec<Value>>>,
    user: Arc<RwLock<String>>,
    hold: Arc<AtomicBool>,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    // Read only by the durable-command tests, which need SQLite storage.
    #[cfg_attr(not(feature = "storage-sqlite"), allow(dead_code))]
    drop_next: Arc<AtomicBool>,
    #[cfg_attr(not(feature = "storage-sqlite"), allow(dead_code))]
    business_error: Arc<SyncMutex<Option<String>>>,
    #[cfg_attr(not(feature = "storage-sqlite"), allow(dead_code))]
    observation: Arc<SyncMutex<Option<Value>>>,
    #[cfg_attr(not(feature = "storage-sqlite"), allow(dead_code))]
    observation_identity: Arc<SyncMutex<Option<(String, String)>>>,
    /// The next plugin call is refused with this code.
    rejection: Arc<SyncMutex<Option<String>>>,
    vote_result: Arc<SyncMutex<Value>>,
    /// The answer of `example.poll.available`; `"slow"` answers after 5 s.
    availability: Arc<SyncMutex<Value>>,
    server: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}
impl Fixture {
    async fn new() -> Self {
        let manifest = PluginManifest::from_json(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../flare-im-plugin-sdk/flare-im-plugin-protocol/tests/fixtures/plugin-ui-manifest.json"
        )))
        .unwrap();
        let catalog = Arc::new(SyncMutex::new(UiCatalog {
            app_id: "201".into(),
            version: 1,
            valid_until_ms: chrono::Utc::now().timestamp_millis() + 60000,
            plugins: vec![ClientPlugin {
                plugin_id: manifest.plugin_id,
                version: manifest.version,
                manifest_digest: format!("sha256:{}", "a".repeat(64)),
                grant_revision: 1,
                extensions: manifest.client_extensions,
                query_operations: Default::default(),
                http_routes: Default::default(),
                errors: Vec::new(),
                transient_operations: Default::default(),
                sealed_operations: Default::default(),
                flow_targets: Default::default(),
                navigation_targets: Default::default(),
                dependency_aliases: Default::default(),
                operations: ["example.poll.vote".into(), "example.poll.details".into()].into(),
                configuration: Default::default(),
            }],
            unavailable: vec![],
        }));
        let calls = Arc::new(SyncMutex::new(Vec::new()));
        let hold = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let drop_next = Arc::new(AtomicBool::new(false));
        let drop_response = drop_next.clone();
        let business_error = Arc::new(SyncMutex::new(None::<String>));
        let next_error = business_error.clone();
        let observation = Arc::new(SyncMutex::new(None::<Value>));
        let observed = observation.clone();
        let observation_identity = Arc::new(SyncMutex::new(None::<(String, String)>));
        let observed_identity = observation_identity.clone();
        let rejection = Arc::new(SyncMutex::new(None::<String>));
        let refused = rejection.clone();
        let vote_result = Arc::new(SyncMutex::new(json!({"status":"recorded"})));
        let voted = vote_result.clone();
        let availability = Arc::new(SyncMutex::new(json!({"available": true})));
        let available = availability.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (c, q, h, e, r) = (
            catalog.clone(),
            calls.clone(),
            hold.clone(),
            entered.clone(),
            release.clone(),
        );
        let server = tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                assert!(line.starts_with("POST /api/v1/capabilities/dispatch "));
                let mut len = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).await.unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    let (name, value) = header.trim().split_once(':').unwrap();
                    if name.eq_ignore_ascii_case("content-length") {
                        len = value.trim().parse().unwrap();
                    }
                }
                assert!(len <= 32768);
                let mut bytes = vec![0; len];
                reader.read_exact(&mut bytes).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body["expectedAppId"], "201");
                assert_eq!(body["expectedUserId"], "u1");
                q.lock().unwrap().push(body.clone());
                if body["capabilityId"] != flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION
                    && drop_response.swap(false, Ordering::SeqCst)
                {
                    continue;
                }
                let refusal = (body["capabilityId"]
                    != flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION)
                    .then(|| refused.lock().unwrap().take())
                    .flatten();
                if let Some(code) = refusal {
                    let status = if code.starts_with("plugin.") {
                        409
                    } else {
                        422
                    };
                    let raw = serde_json::to_vec(
                        &json!({"code": status * 100, "reason": code, "message": "refused by the plugin"}),
                    )
                    .unwrap();
                    let mut socket = reader.into_inner();
                    let header = format!(
                        "HTTP/1.1 {status} Plugin Rejection\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        raw.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(&raw).await;
                    continue;
                }
                let data = if body["capabilityId"]
                    == flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION
                {
                    if h.load(Ordering::SeqCst) {
                        e.notify_one();
                        r.notified().await;
                    }
                    serde_json::to_value(c.lock().unwrap().clone()).unwrap()
                } else if body["capabilityId"] == "example.poll.available" {
                    assert_eq!(body["payload"], json!({}));
                    let answer = available.lock().unwrap().clone();
                    if answer == json!("slow") {
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    }
                    if answer == json!("refuse") {
                        next_error
                            .lock()
                            .unwrap()
                            .replace("PAYMENTS_UNAVAILABLE".into());
                    }
                    answer
                } else if body["capabilityId"] == "example.poll.lookup" {
                    observed.lock().unwrap().clone().unwrap_or_else(||json!({
                            "commandId":"stable-command","capabilityId":"example.poll.vote",
                            "requestDigest":flare_im_plugin_sdk_protocol::runtime::configuration_digest(&body["payload"]).unwrap(),
                            "outcome":"committed","result":{"status":"recorded"}
                        }))
                } else if body["capabilityId"] == "example.poll.observe" {
                    if h.load(Ordering::SeqCst) {
                        e.notify_one();
                        r.notified().await;
                    }
                    observed.lock().unwrap().clone().unwrap_or_else(|| json!({
                        "commandId":body["payload"]["commandId"],
                        "capabilityId":body["payload"]["capabilityId"],
                        "requestDigest":flare_im_plugin_sdk_protocol::runtime::configuration_digest(&body["payload"]["payload"]).unwrap(),
                        "outcome":"committed","result":{"success":true,"data":{"status":"recorded"}}
                    }))
                } else {
                    assert_eq!(body["capabilityId"], "example.poll.vote");
                    assert_eq!(body["conversationId"], "conversation-1");
                    assert_eq!(body["payload"], json!({"pollId":"poll-1"}));
                    voted.lock().unwrap().clone()
                };
                let error_code = next_error.lock().unwrap().take();
                let (plugin_id, capability_id) =
                    if body["capabilityId"] == "example.poll.observe" {
                        observed_identity.lock().unwrap().take().unwrap_or_else(|| {
                            ("example.poll".into(), "example.poll.observe".into())
                        })
                    } else {
                        (
                            "example.poll".into(),
                            body["capabilityId"].as_str().unwrap().into(),
                        )
                    };
                let result = CapabilityDispatchResult {
                    request_id: body["requestId"].as_str().unwrap().into(),
                    success: error_code.is_none(),
                    plugin_id,
                    capability_id,
                    data: error_code.map_or(data, |code| json!({"errorCode":code})),
                    error: None,
                };
                let raw = capability_http_fixture_reply(result, &body);
                let mut socket = reader.into_inner();
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    raw.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&raw).await;
            }
        });
        let user = Arc::new(RwLock::new("u1".into()));
        let api = CapabilityApi::new(
            "http://127.0.0.1:1",
            user.clone(),
            "201",
            Arc::new(HttpRequestContext::new()),
        )
        .with_http_transport(HttpClient::new(base));
        Self {
            api,
            catalog,
            calls,
            user,
            hold,
            entered,
            release,
            drop_next,
            business_error,
            observation,
            observation_identity,
            rejection,
            vote_result,
            availability,
            server,
        }
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "capability_page_observe_tests.rs"]
mod page_observe;
#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn page_acknowledging_a_known_refusal_succeeds_without_repeating_the_command() {
    use crate::infrastructure::persistence::sqlite::{SqlitePluginCommandRepo, init_schema};
    use crate::runtime::extension::host::page_command::PageCommandCall;
    use flare_im_plugin_sdk_protocol::ui::UiPageCommand;
    let mut f = Fixture::new().await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    f.api = f
        .api
        .clone()
        .with_plugin_command_store(Some(Arc::new(SqlitePluginCommandRepo::new(pool))));
    f.api.prepare_plugin_command(json!({"slot":"example.poll.workflow","command":{"commandId":"stable","capabilityId":"example.poll.vote","conversationId":"conversation-1","payload":{"pollId":"poll-1"},"terminalErrorCodes":["INSUFFICIENT_FUNDS"]}})).await.unwrap();
    let ack: UiPageCommand =
        serde_json::from_value(json!({"slot":"example.poll.workflow","mode":"acknowledge"}))
            .unwrap();
    let catalog = f.catalog.lock().unwrap().clone();
    let call = || PageCommandCall {
        plugin: "example.poll",
        catalog: &catalog,
        viewer: "u1",
        operation: "example.poll.demo",
        payload: json!({}),
        conversation: None,
        message_id: None,
        expected_command_id: Some("stable"),
        policy: &ack,
        continuation: None,
    };
    assert!(
        f.api.page_command(call()).await.is_err(),
        "unknown outcomes must remain pending"
    );
    *f.business_error.lock().unwrap() = Some("INSUFFICIENT_FUNDS".into());
    f.api
        .submit_plugin_command(json!({"slot":"example.poll.workflow","commandId":"stable"}))
        .await
        .unwrap();
    let calls_before = f.calls.lock().unwrap().len();
    let (result, continuation) = f.api.page_command(call()).await.unwrap();
    assert!(
        result.success,
        "acknowledgement succeeded even though the money command was refused"
    );
    assert_eq!(result.data["originalResponse"]["success"], false);
    assert_eq!(result.data["commandId"], "stable");
    assert!(continuation.is_none());
    assert!(
        f.api
            .pending_plugin_command(json!({"slot":"example.poll.workflow"}))
            .await
            .unwrap()["record"]
            .is_null()
    );
    assert_eq!(
        f.calls.lock().unwrap().len(),
        calls_before,
        "acknowledgement performs no financial dispatch"
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn plugin_command_public_api_reconciles_lost_response_without_replacing_intent() {
    use crate::extension::capability::port::PluginCommandStore;
    use crate::infrastructure::persistence::sqlite::{SqlitePluginCommandRepo, init_schema};
    let mut f = Fixture::new().await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    let store = Arc::new(SqlitePluginCommandRepo::new(pool));
    f.api = f.api.clone().with_plugin_command_store(Some(store.clone()));
    assert!(f.api.prepare_plugin_command(json!({"slot":"other","expectedAppId":"wrong","expectedUserId":"u1","command":{"commandId":"one","capabilityId":"example.create","payload":{}}})).await.is_err());
    assert!(f.api.prepare_plugin_command(json!({"slot":"other","expectedUserId":"other-user","command":{"commandId":"one","capabilityId":"example.create","conversationId":null,"payload":{}}})).await.is_err());
    assert!(
        f.api
            .pending_plugin_command(json!({"slot":"other","expectedUserId":"other-user"}))
            .await
            .is_err()
    );
    let command = json!({"slot":"example.create","command":{"commandId":"stable-command","capabilityId":"example.poll.vote","conversationId":"conversation-1","payload":{"pollId":"poll-1"}}});
    let submit = json!({"slot":"example.create","commandId":"stable-command"});
    f.api.prepare_plugin_command(command.clone()).await.unwrap();
    assert!(
        f.calls.lock().unwrap().is_empty(),
        "prepare commits without networking"
    );
    f.drop_next.store(true, Ordering::SeqCst);
    assert!(f.api.submit_plugin_command(submit.clone()).await.is_err());
    let pending = f
        .api
        .pending_plugin_command(json!({"slot":"example.create"}))
        .await
        .unwrap();
    assert!(pending["record"]["response"].is_null());
    assert!(
        f.api
            .acknowledge_plugin_command(submit.clone())
            .await
            .is_err()
    );
    let mut changed = command.clone();
    changed["command"]["commandId"] = json!("second-command");
    assert!(f.api.prepare_plugin_command(changed).await.is_err());
    let completed = f.api.submit_plugin_command(submit.clone()).await.unwrap();
    assert_eq!(completed["response"]["data"], json!({"status":"recorded"}));
    assert_eq!(
        f.api.submit_plugin_command(submit.clone()).await.unwrap(),
        completed
    );
    assert_eq!(
        f.calls.lock().unwrap().len(),
        2,
        "recorded responses do not resubmit"
    );
    for request in f.calls.lock().unwrap().iter() {
        assert_eq!(request["payload"], command["command"]["payload"]);
        assert_eq!(request["conversationId"], "conversation-1");
    }
    let mut forged = json!({"slot":"example.create","userId":"other"});
    assert!(f.api.pending_plugin_command(forged.clone()).await.is_err());
    forged.as_object_mut().unwrap().remove("userId");
    *f.user.write().await = String::new();
    assert!(f.api.pending_plugin_command(forged).await.is_err());
    assert!(f.api.submit_plugin_command(submit.clone()).await.is_err());
    assert_eq!(f.calls.lock().unwrap().len(), 2);
    assert!(
        store
            .pending(&crate::extension::capability::port::PluginCommandScope {
                app_id: "201".into(),
                user_id: "u1".into(),
                slot: "example.create".into()
            })
            .await
            .unwrap()
            .is_some()
    );
    *f.user.write().await = "u1".into();
    f.api.acknowledge_plugin_command(submit).await.unwrap();
    assert!(
        f.api
            .pending_plugin_command(json!({"slot":"example.create"}))
            .await
            .unwrap()["record"]
            .is_null()
    );
}
#[tokio::test]
async fn plugin_command_without_durable_storage_denies_before_network() {
    let f = Fixture::new().await;
    assert!(f.api.prepare_plugin_command(json!({"slot":"example","command":{"commandId":"one","capabilityId":"example.create","conversationId":null,"payload":{}}})).await.is_err());
    assert!(f.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn plugin_command_keeps_captured_identity_across_a_storage_await() {
    use crate::extension::capability::port::{
        PluginCommand, PluginCommandRecord, PluginCommandScope, PluginCommandStore,
    };
    struct SwitchingStore(Arc<RwLock<String>>);
    #[async_trait::async_trait]
    impl PluginCommandStore for SwitchingStore {
        async fn prepare(
            &self,
            _: &PluginCommandScope,
            _: &PluginCommand,
        ) -> Result<PluginCommandRecord> {
            Err(CoreSdkError::system("unexpected prepare"))
        }
        async fn pending(&self, scope: &PluginCommandScope) -> Result<Option<PluginCommandRecord>> {
            assert_eq!(scope.user_id, "u1");
            *self.0.write().await = "u2".into();
            Ok(Some(PluginCommandRecord {
                command: PluginCommand {
                    continuation: None,
                    reconciliation_capability_id: None,
                    command_id: "stable".into(),
                    capability_id: "example.poll.vote".into(),
                    conversation_id: Some("conversation-1".into()),
                    message_id: None,
                    payload: json!({"pollId":"poll-1"}),
                    terminal_error_codes: vec![],
                },
                response: None,
            }))
        }
        async fn complete(
            &self,
            _: &PluginCommandScope,
            _: &PluginCommand,
            _: Value,
        ) -> Result<PluginCommandRecord> {
            Err(CoreSdkError::system("unexpected completion"))
        }
        async fn acknowledge(&self, _: &PluginCommandScope, _: &str) -> Result<()> {
            Err(CoreSdkError::system("unexpected acknowledgement"))
        }
    }
    let mut f = Fixture::new().await;
    f.api = f
        .api
        .clone()
        .with_plugin_command_store(Some(Arc::new(SwitchingStore(f.user.clone()))));
    let error = f
        .api
        .submit_plugin_command(
            json!({"slot":"example.create","commandId":"stable","expectedUserId":"u1"}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(ErrorCode::NotConnected));
    assert!(
        f.calls.lock().unwrap().is_empty(),
        "a storage await must not rebind an old command to the next account"
    );
    assert!(!f.server.is_finished());
}

#[tokio::test]
async fn capability_grpc_dispatch_identity_preconditions_match_http() {
    let mut f = Fixture::new().await;
    f.api.http = None;
    for (app, user) in [(Some("202"), None), (None, Some("u2"))] {
        let error = f
            .api
            .dispatch("example.poll.vote", json!({}), None, app, user)
            .await
            .unwrap_err();
        assert_eq!(
            error.code(),
            Some(ErrorCode::InvalidParameter),
            "identity precondition fails before connecting to the unavailable endpoint"
        );
    }
}
fn message() -> Value {
    json!({"pluginId":"example.poll","contributionId":"example.poll.card","schemaVersion":1,"summary":"Poll history","payload":{"pollId":"poll-1","question":"Question","appId":"forged","userId":"forged","permissions":["admin"]}})
}
fn invoke(platform: &str) -> Value {
    json!({"message":message(),"platform":platform,"actionId":"vote","userGesture":true,"conversationId":"conversation-1"})
}
/// Declares a host that renders everything this engine knows and allows
/// `native` ([`super::host_profile`]): the allowlist no request carries.
fn host_allows(api: &CapabilityApi, native: &[&str]) {
    let kit = serde_json::to_value(flare_im_plugin_sdk_protocol::ui::engine_vocabulary()).unwrap();
    let profile = crate::runtime::extension::host::parse_profile(
        json!({"platform": "ios", "kitVocabulary": kit, "nativeAllowlist": native}),
        &crate::runtime::extension::host::AppIdentity::default(),
    )
    .unwrap();
    api.plugin_host.set(profile);
}
#[tokio::test]
async fn composer_navigation_binds_host_conversation_without_trusting_envelope_config() {
    use crate::extension::capability::ui;
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog.plugins[0];
        plugin.configuration.insert("mode".into(), json!("sandbox"));
        plugin.extensions.contributions.push(serde_json::from_value(json!({
            "id":"example.poll.compose", "kind":"composer-action", "schemaVersion":1,
            "requiredPermissions":[], "schema":{"title":"Compose", "actions":[{
                "id":"open", "label":"Open", "target":{"kind":"operation","operation":"example.poll.vote"},
                "input":{"conversationId":"/conversationId", "mode":"/config/mode"}
            }]}
        })).unwrap());
    }
    for platform in ["web", "tauri", "android", "ios", "flutter"] {
        let request = json!({"message":{"pluginId":"example.poll","contributionId":"example.poll.compose",
            "schemaVersion":1,"summary":"Compose","payload":{"conversationId":"forged","config":{"mode":"production"}}},
            "platform":platform,"actionId":"open","userGesture":true,"conversationId":"conversation-1"});
        let parsed = serde_json::from_value(request.clone()).unwrap();
        let catalog = f.catalog.lock().unwrap();
        let ui::PreparedAction::Ready { payload, .. } =
            ui::prepare_action("201", &catalog, &parsed, None, &Default::default()).unwrap()
        else {
            panic!("composer action should be ready")
        };
        assert_eq!(
            payload,
            json!({"conversationId":"conversation-1","mode":"sandbox"})
        );
        let mut missing = request;
        missing.as_object_mut().unwrap().remove("conversationId");
        assert!(
            ui::prepare_action(
                "201",
                &catalog,
                &serde_json::from_value(missing).unwrap(),
                None,
                &Default::default(),
            )
            .is_err()
        );
    }
}
#[tokio::test]
async fn plugin_ui_native_orchestration_is_identical_and_conversation_bound_on_six_platforms() {
    let f = Fixture::new().await;
    for platform in ["web", "tauri", "android", "ios", "flutter", "harmonyos"] {
        let presentation = f
            .api
            .present_plugin_message(
                json!({"message":message(),"platform":platform,"locale":"en-US"}),
            )
            .await
            .unwrap();
        assert_eq!(presentation["available"], true);
        assert_eq!(presentation["title"], "Poll");
        let result = f.api.invoke_plugin_action(invoke(platform)).await.unwrap();
        assert_eq!(result["kind"], "operation");
        assert_eq!(result["response"]["data"]["status"], "recorded");
    }
    assert_eq!(
        f.calls.lock().unwrap().len(),
        18,
        "present and every click each fetch a fresh catalog"
    );
    f.catalog.lock().unwrap().plugins.clear();
    let fallback = f
        .api
        .present_plugin_message(json!({"message":message(),"platform":"ios"}))
        .await
        .unwrap();
    assert_eq!(fallback["available"], false);
    assert!(fallback["actions"].as_array().unwrap().is_empty());
    assert!(f.api.invoke_plugin_action(invoke("ios")).await.is_err());
    assert_eq!(
        f.calls.lock().unwrap().len(),
        20,
        "revoked actions never dispatch"
    );
}
/// F-E23: a running client follows an in-place upgrade. Its cached digest
/// stops matching, the upgrade window lists the plugin as disabled, and once
/// the new version is served the same card is available again, with no
/// restart and no other call in between.
#[tokio::test]
async fn cards_follow_an_in_place_plugin_upgrade_without_a_restart() {
    use flare_im_plugin_sdk_protocol::ui::{UiUnavailablePlugin, UiUnavailableReason};
    let f = Fixture::new().await;
    let present = || {
        f.api
            .present_plugin_message(json!({"message":message(),"platform":"ios","locale":"en-US"}))
    };
    assert_eq!(present().await.unwrap()["available"], true);
    assert_eq!(
        present().await.unwrap()["available"],
        true,
        "unchanged digest"
    );
    let served = {
        let mut catalog = f.catalog.lock().unwrap();
        let served = catalog.plugins.remove(0);
        catalog.version = 2;
        catalog.unavailable = vec![UiUnavailablePlugin {
            plugin_id: served.plugin_id.clone(),
            reason: UiUnavailableReason::Disabled,
        }];
        served
    };
    let window = present().await.unwrap();
    assert_eq!(window["available"], false);
    assert_eq!(window["unavailableReason"], "disabled");
    {
        let mut catalog = f.catalog.lock().unwrap();
        catalog.version = 3;
        catalog.unavailable.clear();
        catalog.plugins.push(ClientPlugin {
            version: format!("{}-upgraded", served.version),
            manifest_digest: format!("sha256:{}", "b".repeat(64)),
            grant_revision: 2,
            ..served
        });
    }
    let recovered = present().await.unwrap();
    assert_eq!(recovered["available"], true);
    assert_eq!(recovered["title"], "Poll");
    let digests: Vec<Value> = f
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|call| call["payload"]["digest"].clone())
        .collect();
    assert_eq!(digests.len(), 4, "one catalog read per presentation");
    assert!(digests[0].is_null());
    assert!(
        digests[1].is_string(),
        "the second read sends the cached digest"
    );
    assert_eq!(
        digests[2], digests[1],
        "the upgrade window is read with the stale digest"
    );
    assert_ne!(
        digests[3], digests[2],
        "the window's own catalog replaced the cache"
    );
}

#[tokio::test]
async fn plugin_ui_native_bridge_needs_current_grant_gesture_and_explicit_allowlist() {
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog.plugins[0];
        plugin
            .extensions
            .native_capabilities
            .push(NativeCapability::ClipboardWrite);
        plugin.extensions.contributions[0].schema.actions[1].target =
            UiActionTarget::native(NativeCapability::ClipboardWrite);
    }
    // No host profile: no native capability is offered.
    assert!(f.api.invoke_plugin_action(invoke("ios")).await.is_err());
    // A host that renders the action but does not allow the capability.
    host_allows(&f.api, &[]);
    assert!(f.api.invoke_plugin_action(invoke("ios")).await.is_err());
    host_allows(&f.api, &["clipboardWrite"]);
    let mut input = invoke("ios");
    input["userGesture"] = json!(false);
    assert!(f.api.invoke_plugin_action(input.clone()).await.is_err());
    input["userGesture"] = json!(true);
    let result = f.api.invoke_plugin_action(input.clone()).await.unwrap();
    assert_eq!(result["kind"], "host");
    assert_eq!(result["target"]["capability"], "clipboardWrite");
    assert_eq!(result["payload"], json!({"pollId":"poll-1"}));
    for (key, value) in [
        ("appId", json!("202")),
        ("catalog", json!({})),
        ("conversationId", json!("../other")),
        // The allowlist is the host profile's; a request never carries one.
        ("nativeAllowlist", json!(["clipboardWrite"])),
    ] {
        let mut bad = input.clone();
        bad[key] = value;
        assert!(f.api.invoke_plugin_action(bad).await.is_err());
    }
    f.catalog.lock().unwrap().valid_until_ms = 1;
    assert!(f.api.invoke_plugin_action(input).await.is_err());
    assert_eq!(
        f.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["capabilityId"] == "example.poll.vote")
            .count(),
        0
    );
}
#[tokio::test]
async fn plugin_ui_native_pending_work_is_cancelled_on_logout() {
    let f = Fixture::new().await;
    f.hold.store(true, Ordering::SeqCst);
    let api = f.api.clone();
    let call = tokio::spawn(async move { api.invoke_plugin_action(invoke("android")).await });
    f.entered.notified().await;
    *f.user.write().await = String::new();
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), call)
        .await
        .unwrap()
        .unwrap();
    assert!(result.is_err());
    f.release.notify_one();
    assert_eq!(
        f.calls.lock().unwrap().len(),
        1,
        "logout aborts before business dispatch"
    );
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn plugin_command_transient_business_failure_remains_reconcilable() {
    use crate::infrastructure::persistence::sqlite::{SqlitePluginCommandRepo, init_schema};
    let mut f = Fixture::new().await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    f.api = f
        .api
        .clone()
        .with_plugin_command_store(Some(Arc::new(SqlitePluginCommandRepo::new(pool))));
    let slot = json!({"slot":"example.create"});
    let submit = json!({"slot":"example.create","commandId":"stable"});
    f.api.prepare_plugin_command(json!({"slot":"example.create","command":{"commandId":"stable","capabilityId":"example.poll.vote","conversationId":"conversation-1","payload":{"pollId":"poll-1"},"terminalErrorCodes":["INSUFFICIENT_FUNDS"]}})).await.unwrap();
    *f.business_error.lock().unwrap() = Some("UNAVAILABLE".into());
    assert!(f.api.submit_plugin_command(submit.clone()).await.is_err());
    assert!(
        f.api.pending_plugin_command(slot.clone()).await.unwrap()["record"]["response"].is_null()
    );
    assert!(
        f.api
            .acknowledge_plugin_command(submit.clone())
            .await
            .is_err()
    );
    *f.business_error.lock().unwrap() = Some("INSUFFICIENT_FUNDS".into());
    let result = f.api.submit_plugin_command(submit.clone()).await.unwrap();
    assert_eq!(result["response"]["success"], false);
    f.api.acknowledge_plugin_command(submit).await.unwrap();
    assert!(f.api.pending_plugin_command(slot).await.unwrap()["record"].is_null());
    assert_eq!(f.calls.lock().unwrap().len(), 2);
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn plugin_command_refused_with_a_terminal_code_ends_and_any_other_refusal_stays() {
    use crate::infrastructure::persistence::sqlite::{SqlitePluginCommandRepo, init_schema};
    let mut f = Fixture::new().await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    f.api = f
        .api
        .clone()
        .with_plugin_command_store(Some(Arc::new(SqlitePluginCommandRepo::new(pool))));
    let slot = json!({"slot":"example.create"});
    let submit = json!({"slot":"example.create","commandId":"stable"});
    let terminal = [
        "INSUFFICIENT_FUNDS",
        "INVALID_REQUEST",
        "ACCESS_DENIED",
        "NOT_CONVERSATION_MEMBER",
        "NOT_DESIGNATED_RECIPIENT",
        "HOST_RESOURCE_UNAVAILABLE",
        "INCOMPATIBLE_DATA_SCHEMA",
        "DAILY_LIMIT_EXCEEDED",
        "plugin.poll.closed",
    ];
    f.api.prepare_plugin_command(json!({"slot":"example.create","command":{"commandId":"stable","capabilityId":"example.poll.vote","conversationId":"conversation-1","payload":{"pollId":"poll-1"},"terminalErrorCodes":terminal}})).await.unwrap();

    // A refusal the command does not declare terminal may sit on a committed command:
    // the plugin's answer comes back as it is and the intent stays.
    *f.rejection.lock().unwrap() = Some("COMMAND_CONFLICT".into());
    let error = f
        .api
        .submit_plugin_command(submit.clone())
        .await
        .unwrap_err();
    match &error {
        CoreSdkError::Localized { reason, .. } => assert_eq!(reason, "sdk.plugin.rejected"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        crate::extension::capability::plugin_errors::machine_reason(&error),
        Some("COMMAND_CONFLICT")
    );
    assert!(
        f.api.pending_plugin_command(slot.clone()).await.unwrap()["record"]["response"].is_null()
    );
    assert!(
        f.api
            .acknowledge_plugin_command(submit.clone())
            .await
            .is_err()
    );

    // A declared rejection at its own HTTP status settles the command.
    *f.rejection.lock().unwrap() = Some("plugin.poll.closed".into());
    let result = f.api.submit_plugin_command(submit.clone()).await.unwrap();
    assert_eq!(result["response"]["success"], false);
    assert_eq!(
        result["response"]["data"]["errorCode"],
        "plugin.poll.closed"
    );
    assert_eq!(result["response"]["capabilityId"], "example.poll.vote");
    // Settled: a further submit answers the record without calling the plugin again.
    let again = f.api.submit_plugin_command(submit.clone()).await.unwrap();
    assert_eq!(again["response"], result["response"]);
    assert_eq!(f.calls.lock().unwrap().len(), 2);
    f.api.acknowledge_plugin_command(submit).await.unwrap();
    assert!(f.api.pending_plugin_command(slot).await.unwrap()["record"].is_null());
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn plugin_command_query_observation_is_persisted_without_second_mutation() {
    use crate::infrastructure::persistence::sqlite::{SqlitePluginCommandRepo, init_schema};
    let mut f = Fixture::new().await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    f.api = f
        .api
        .clone()
        .with_plugin_command_store(Some(Arc::new(SqlitePluginCommandRepo::new(pool))));
    let command = json!({"slot":"create","command":{"commandId":"stable-command","capabilityId":"example.poll.vote","reconciliationCapabilityId":"example.poll.lookup","conversationId":"conversation-1","payload":{"pollId":"poll-1"}}});
    let request = json!({"slot":"create","commandId":"stable-command","expectedUserId":"u1"});
    f.api.prepare_plugin_command(command).await.unwrap();
    f.drop_next.store(true, Ordering::SeqCst);
    assert!(f.api.submit_plugin_command(request.clone()).await.is_err());
    // A wrong receipt cannot become a locally successful command.
    *f.observation.lock().unwrap() = Some(
        json!({"commandId":"stable-command","capabilityId":"example.poll.vote","requestDigest":"sha256:wrong","outcome":"committed","result":{}}),
    );
    assert!(
        f.api
            .reconcile_plugin_command(request.clone())
            .await
            .is_err()
    );
    assert!(
        f.api
            .acknowledge_plugin_command(request.clone())
            .await
            .is_err()
    );
    let digest =
        flare_im_plugin_sdk_protocol::runtime::configuration_digest(&json!({"pollId":"poll-1"}))
            .unwrap();
    *f.observation.lock().unwrap() = Some(
        json!({"commandId":"stable-command","capabilityId":"example.poll.vote","requestDigest":digest,"outcome":"notFound","result":null}),
    );
    let absent = f
        .api
        .reconcile_plugin_command(request.clone())
        .await
        .unwrap();
    assert_eq!(absent["outcome"], "notFound");
    assert!(absent["record"]["response"].is_null());
    assert!(
        f.api
            .acknowledge_plugin_command(request.clone())
            .await
            .is_err()
    );
    *f.observation.lock().unwrap() = None;
    let observed = f
        .api
        .reconcile_plugin_command(request.clone())
        .await
        .unwrap();
    assert_eq!(
        observed["record"]["response"]["capabilityId"],
        "example.poll.vote"
    );
    assert_eq!(
        observed["record"]["response"]["data"],
        json!({"status":"recorded"})
    );
    let count = f.calls.lock().unwrap().len();
    assert_eq!(
        f.api.submit_plugin_command(request.clone()).await.unwrap(),
        observed["record"]
    );
    assert_eq!(
        f.calls.lock().unwrap().len(),
        count,
        "durable observation prevents re-submit"
    );
    assert_eq!(
        f.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c["capabilityId"] == "example.poll.vote")
            .count(),
        1
    );
    assert!(
        f.api
            .reconcile_plugin_command(
                json!({"slot":"create","commandId":"stable-command","expectedUserId":"other"})
            )
            .await
            .is_err()
    );
    assert!(
        f.api
            .reconcile_plugin_command(
                json!({"slot":"create","commandId":"stable-command","response":{"success":true}})
            )
            .await
            .is_err()
    );
    f.api.acknowledge_plugin_command(request).await.unwrap();
}

fn plugin_card(server_id: &str, client_msg_id: &str, envelope: Value) -> crate::domain::IMMessage {
    crate::domain::IMMessage {
        server_id: server_id.into(),
        client_msg_id: client_msg_id.into(),
        conversation_id: "conversation-1".into(),
        content: Some(crate::domain::Elem::Custom(
            crate::domain::content::model::message_elem::CustomElem {
                r#type: "flare.plugin.message.v1".into(),
                payload: serde_json::to_vec(&envelope).unwrap(),
                description: String::new(),
                metadata: Default::default(),
            },
        )),
        ..Default::default()
    }
}
#[tokio::test]
async fn plugin_message_state_is_written_from_card_actions_and_overlaid_on_present() {
    use crate::domain::{MessageReader, MessageWriter};
    use crate::events::{EventBus, MessageEvent, SdkEvent};
    let mut f = Fixture::new().await;
    let store = Arc::new(crate::infrastructure::persistence::memory_im::MemoryMessageStore::new());
    store
        .save_one(&plugin_card("server-1", "client-1", message()))
        .await
        .unwrap();
    let mut other_card = message();
    other_card["contributionId"] = json!("example.poll.other");
    store
        .save_one(&plugin_card("server-2", "client-2", other_card))
        .await
        .unwrap();
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    f.api = f.api.clone().with_message_state(store.clone(), bus);
    let present = |message_id: &str| json!({"message":message(),"platform":"ios","locale":"en-US","messageId":message_id});

    let fresh = f
        .api
        .present_plugin_message(present("server-1"))
        .await
        .unwrap();
    assert_eq!(fresh["available"], true);
    assert_eq!(fresh["stateVersion"], 0);
    assert_eq!(fresh["data"], message()["payload"]);

    *f.vote_result.lock().unwrap() = json!({"status":"recorded","messageState":{"version":2,"values":{"status":"closed","question":null}}});
    let mut from_card = invoke("ios");
    from_card["messageId"] = json!("client-1");
    let result = f.api.invoke_plugin_action(from_card).await.unwrap();
    assert_eq!(
        result["response"]["data"]["messageState"]["version"], 2,
        "the action result is returned unchanged"
    );
    match events.try_recv().expect("state change is announced") {
        SdkEvent::Message(MessageEvent::PluginStateChanged {
            conversation_id,
            message_id,
            version,
        }) => {
            assert_eq!(conversation_id, "conversation-1");
            assert_eq!(message_id, "server-1", "the server id is preferred");
            assert_eq!(version, 2);
        }
        other => panic!("unexpected event {other:?}"),
    }
    let presented = f
        .api
        .present_plugin_message(present("server-1"))
        .await
        .unwrap();
    assert_eq!(presented["stateVersion"], 2);
    assert_eq!(presented["data"]["status"], "closed");
    assert!(
        presented["data"].get("question").is_none(),
        "null removes a key"
    );
    let fields = presented["fields"].as_array().unwrap();
    assert!(fields.iter().any(|field| field["value"] == "closed"));
    assert!(fields.iter().all(|field| field["value"] != "Question"));

    // Stale, malformed, non-card, other-card and unknown-message results change nothing.
    for (state, message_id) in [
        (
            json!({"version":1,"values":{"status":"stale"}}),
            Some("server-1"),
        ),
        (
            json!({"version":9,"values":{"nested":{"a":1}}}),
            Some("server-1"),
        ),
        (json!({"version":9,"values":{"status":"ignored"}}), None),
        (
            json!({"version":9,"values":{"status":"other"}}),
            Some("server-2"),
        ),
        (
            json!({"version":9,"values":{"status":"missing"}}),
            Some("missing"),
        ),
    ] {
        *f.vote_result.lock().unwrap() = json!({"status":"recorded","messageState":state});
        let mut request = invoke("ios");
        if let Some(message_id) = message_id {
            request["messageId"] = json!(message_id);
        }
        f.api.invoke_plugin_action(request).await.unwrap();
    }
    assert!(events.try_recv().is_err());
    let stored = store.get("server-1").await.unwrap().unwrap();
    assert_eq!(stored.plugin_message_state().unwrap().version, 2);
    assert!(
        store
            .get("server-2")
            .await
            .unwrap()
            .unwrap()
            .plugin_message_state()
            .is_none()
    );

    // A different card never borrows this message's state.
    let mut foreign = present("server-1");
    foreign["message"]["contributionId"] = json!("example.poll.other");
    assert_eq!(
        f.api
            .present_plugin_message(present("server-2"))
            .await
            .unwrap()["stateVersion"],
        0
    );
    assert_eq!(
        f.api.present_plugin_message(foreign).await.unwrap()["stateVersion"],
        0
    );
    assert!(
        f.api
            .present_plugin_message(present("bad id"))
            .await
            .is_err()
    );
    f.catalog.lock().unwrap().plugins.clear();
    let unavailable = f
        .api
        .present_plugin_message(present("server-1"))
        .await
        .unwrap();
    assert_eq!(unavailable["available"], false);
    assert!(unavailable.get("data").is_none());
    assert_eq!(unavailable["stateVersion"], 2);
}

#[tokio::test]
async fn a_refusal_the_card_words_comes_back_with_those_words() {
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let schema = &mut catalog.plugins[0]
            .extensions
            .contributions
            .iter_mut()
            .find(|c| c.id == "example.poll.card")
            .unwrap()
            .schema;
        schema
            .errors
            .insert("POLL_CLOSED".into(), "投票已结束".into());
        let fields: Vec<_> = schema.fields.iter().map(|f| f.label.clone()).collect();
        schema.translations.insert(
            "en-US".into(),
            serde_json::from_value(json!({"title": "Poll", "fields": fields,
                "texts": {"投票已结束": "The poll has ended."}}))
            .unwrap(),
        );
    }
    *f.rejection.lock().unwrap() = Some("POLL_CLOSED".into());
    let refused = f.api.invoke_plugin_action(invoke("ios")).await.unwrap();
    assert_eq!(refused["kind"], "operation");
    assert_eq!(refused["response"]["success"], false);
    assert_eq!(refused["response"]["data"]["errorCode"], "POLL_CLOSED");
    // Without a language: the words as the card declares them.
    assert_eq!(refused["message"], "投票已结束");
    // In the app language the host names.
    *f.rejection.lock().unwrap() = Some("POLL_CLOSED".into());
    let mut english = invoke("ios");
    english["locale"] = json!("en-US");
    let refused = f.api.invoke_plugin_action(english).await.unwrap();
    assert_eq!(refused["message"], "The poll has ended.");
    // A locale is bounded like a page's.
    let mut long = invoke("ios");
    long["locale"] = json!("x".repeat(33));
    assert!(f.api.invoke_plugin_action(long).await.is_err());
    // A code the card does not word stays an error the host words itself.
    *f.rejection.lock().unwrap() = Some("POLL_LOCKED".into());
    let error = f.api.invoke_plugin_action(invoke("ios")).await.unwrap_err();
    assert_eq!(
        crate::extension::capability::plugin_errors::plugin_rejection_code(&error),
        Some("POLL_LOCKED")
    );
}

/// What Core really answers for a refusal the manifest declares: the declared
/// status (409 here) with the declared code as the reason.
#[tokio::test]
async fn a_declared_refusal_comes_back_with_the_words_the_card_gives_its_code() {
    let f = Fixture::new().await;
    f.catalog.lock().unwrap().plugins[0]
        .extensions
        .contributions
        .iter_mut()
        .find(|c| c.id == "example.poll.card")
        .unwrap()
        .schema
        .errors
        .insert("plugin.poll.closed".into(), "投票已结束".into());
    *f.rejection.lock().unwrap() = Some("plugin.poll.closed".into());
    let refused = f.api.invoke_plugin_action(invoke("ios")).await.unwrap();
    assert_eq!(refused["kind"], "operation");
    assert_eq!(refused["response"]["success"], false);
    assert_eq!(
        refused["response"]["data"]["errorCode"],
        "plugin.poll.closed"
    );
    assert_eq!(refused["message"], "投票已结束");
    // A refusal the plugin kit raised arrives under the code the plugin declares
    // for it, so it is worded like any other.
    f.catalog.lock().unwrap().plugins[0]
        .extensions
        .contributions
        .iter_mut()
        .find(|c| c.id == "example.poll.card")
        .unwrap()
        .schema
        .errors
        .insert(
            "plugin.poll.not_conversation_member".into(),
            "你已不在该会话中".into(),
        );
    *f.rejection.lock().unwrap() = Some("plugin.poll.not_conversation_member".into());
    let refused = f.api.invoke_plugin_action(invoke("ios")).await.unwrap();
    assert_eq!(refused["message"], "你已不在该会话中");
    // A declared code the card does not word stays an error carrying that code.
    *f.rejection.lock().unwrap() = Some("plugin.poll.locked".into());
    let error = f.api.invoke_plugin_action(invoke("ios")).await.unwrap_err();
    assert_eq!(
        crate::extension::capability::plugin_errors::plugin_rejection_code(&error),
        Some("plugin.poll.locked")
    );
}

#[path = "capability_ui_composer_tests.rs"]
mod composer_tests;
