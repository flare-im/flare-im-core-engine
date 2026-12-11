use super::*;

use crate::error::ErrorCode;
use crate::events::{EventBus, EventReceiver, PluginEvent, SdkEvent};
use crate::runtime::extension::bundle::flows::{FlowCaller, FlowEntry, FlowPage, FlowSessions};
use flare_im_plugin_sdk_protocol::manifest::{ClientPlatform, FlowRef};
use std::time::Duration;

const PROVIDER: &str = "plugin.provider";
const ENTRY: &str = "plugin.provider.page.entry";
const FLOW: &str = "flow.review";
const ALIAS: &str = "@provider";
const CALLER_PAGE: &str = "example.poll.board";

async fn flows_fixture(enabled: bool, web_entry: bool) -> (Fixture, EventBus) {
    let mut bundle = bundle_json();
    let target = FlowRef {
        plugin_id: Some(ALIAS.into()),
        flow: FLOW.into(),
    };
    bundle
        .permissions
        .insert(flare_im_plugin_sdk_protocol::bridge::BridgePermission::Flow);
    bundle.flows.push(target.clone());
    let bytes = archive_with(16, &bundle);
    let mut served = entry(&bytes);
    served.permissions = bundle.permissions.clone();
    let (mut f, _) = fixture_with(&bytes, served).await;
    let mut profile = f.api.plugin_host.profile().unwrap();
    profile.flow_modal_stack = enabled;
    f.api.plugin_host.set(profile);
    let bus = EventBus::new();
    f.api.bus = Some(bus.clone());
    {
        let mut catalog = f.catalog.lock().unwrap();
        let source = &mut catalog["plugins"][0];
        source["flowTargets"] = json!([target]);
        source["dependencyAliases"] = json!({"provider":PROVIDER});
        source["extensions"]["contributions"][0]["schema"]["actions"] = json!([{
            "id":"start", "label":"Open", "target":{
                "kind":"flow", "pluginId":PROVIDER, "flow":FLOW, "input":{"item":7}
            },
            "continuation":{"page":CALLER_PAGE, "input":{"previous":"/output/value"}}
        }]);
        let mut provider_page = json!({
            "kind":"page", "id":ENTRY, "schemaVersion":1, "requiredPermissions":[],
            "schema":{"title":"Entry", "actions":[
                {"id":"finish", "label":"Finish", "target":{"kind":"complete","output":{"value":"ok"}}}
            ]}
        });
        let bundles = if web_entry {
            provider_page["variant"] = json!("board");
            provider_page["bundle"] = json!({"id":"board","route":"/"});
            json!([entry(&bytes)])
        } else {
            json!([])
        };
        let flow = json!({
            "kind":"flow", "id":format!("{PROVIDER}.{FLOW}"), "entry":ENTRY,
            "schemaVersion":1, "requiredPermissions":[],
            "inputSchema":{"type":"object","required":["item"],"properties":{"item":{"type":"integer"}}},
            "outputSchema":{"type":"object","required":["value"],"properties":{"value":{"const":"ok"}}}
        });
        catalog["plugins"].as_array_mut().unwrap().push(json!({
            "pluginId":PROVIDER, "version":"0.2.0", "grantRevision":1,
            "manifestDigest":format!("sha256:{}", "b".repeat(64)),
            "extensions":{"platforms":["web"],"contributions":[provider_page, flow],"webBundles":bundles},
            "operations":[]
        }));
    }
    (f, bus)
}

async fn host_request(events: &mut EventReceiver, wanted: &str) -> (u64, Value) {
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if let SdkEvent::Plugin(PluginEvent::CapabilityRequest {
                request_id,
                method,
                request,
            }) = events.recv().await.unwrap()
                && method == wanted
            {
                return (request_id, request);
            }
        }
    })
    .await
    .unwrap()
}

async fn flow_bridge(f: &Fixture, session: &str, id: &str, method: &str, params: Value) -> Value {
    answer(&bridge(f, session, request(id, method, params), false).await)
}

async fn start(f: &Fixture, session: &str, input: Value) -> Value {
    flow_bridge(
        f,
        session,
        "start",
        "flow.start",
        json!({
            "pluginId":ALIAS, "flow":FLOW, "input":input
        }),
    )
    .await
}

async fn web_finish(f: &Fixture, host: &Value, output: Value) {
    let opened = f
        .api
        .plugin_bundle_open(json!({
            "pluginId":host["pluginId"], "contributionId":host["page"], "flowId":host["flowId"],
            "arguments":{"input":{"item":"host cannot replace this"}},
            "conversation":{"id":"conversation-1","type":"group"},
            "locale":"en", "theme":{"mode":"light","tokens":{}},
        }))
        .await
        .unwrap();
    assert_eq!(opened["hello"]["arguments"], host["arguments"]);
    let session = opened["sessionId"].as_str().unwrap();
    let hello = flow_bridge(f, session, "hello", "host.hello", json!({})).await;
    assert!(
        hello["result"]["methods"]
            .as_array()
            .unwrap()
            .contains(&json!("flow.complete"))
    );
    let answer = flow_bridge(
        f,
        session,
        "finish",
        "flow.complete",
        json!({"output":output}),
    )
    .await;
    assert!(answer.get("error").is_none(), "{answer}");
}

#[tokio::test]
async fn flow_alias_opens_the_granted_web_entry_and_returns_only_the_result() {
    let (f, bus) = flows_fixture(true, true).await;
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    let caller = start(&f, &session, json!({"item":7}));
    let host = async {
        let (request_id, host) = host_request(&mut events, "openFlow").await;
        assert_eq!(host["pluginId"], PROVIDER);
        assert_eq!(host["page"], ENTRY);
        assert_eq!(host["conversationId"], "conversation-1");
        assert!(host["parentFlowId"].is_null());
        assert_eq!(host["arguments"]["input"], json!({"item":7}));
        web_finish(&f, &host, json!({"value":"ok"})).await;
        let (close_id, close) = host_request(&mut events, "closeFlow").await;
        assert_eq!(close, json!({"flowId":host["flowId"]}));
        assert!(
            !f.api
                .plugin_host
                .capability_host
                .requests
                .complete(close_id, json!({}))
        );
        assert!(
            !f.api
                .plugin_host
                .capability_host
                .requests
                .complete(request_id, json!({}))
        );
    };
    let (result, ()) = tokio::join!(caller, host);
    assert_eq!(
        result["result"],
        json!({"status":"completed","output":{"value":"ok"}})
    );
}

#[tokio::test]
async fn flow_refuses_unavailable_host_non_entry_completion_and_invalid_input() {
    let (f, bus) = flows_fixture(false, true).await;
    let mut events = bus.subscribe();
    let opened = open(&f).await;
    let session = opened["sessionId"].as_str().unwrap();
    let hello = flow_bridge(&f, session, "hello", "host.hello", json!({})).await;
    let methods = hello["result"]["methods"].as_array().unwrap();
    assert!(!methods.contains(&json!("flow.start")));
    assert!(!methods.contains(&json!("flow.complete")));
    assert_eq!(
        start(&f, session, json!({"item":7})).await["error"]["code"],
        "unavailable"
    );
    assert_eq!(
        flow_bridge(&f, session, "finish", "flow.complete", json!({})).await["error"]["code"],
        "permission_denied"
    );
    let mut profile = f.api.plugin_host.profile().unwrap();
    profile.flow_modal_stack = true;
    f.api.plugin_host.set(profile);
    let capable = open(&f).await;
    assert!(
        capable["hello"]["methods"]
            .as_array()
            .unwrap()
            .contains(&json!("flow.start"))
    );
    let session = capable["sessionId"].as_str().unwrap();
    flow_bridge(&f, session, "hello", "host.hello", json!({})).await;
    assert_eq!(
        flow_bridge(&f, session, "finish", "flow.complete", json!({})).await["error"]["code"],
        "permission_denied"
    );
    assert_eq!(
        start(&f, session, json!({"item":"wrong"})).await["error"]["code"],
        "invalid_params"
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn flow_invalid_output_finishes_failed_without_output() {
    let (f, bus) = flows_fixture(true, true).await;
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    let (result, ()) = tokio::join!(start(&f, &session, json!({"item":1})), async {
        let (_, host) = host_request(&mut events, "openFlow").await;
        web_finish(&f, &host, json!({"value":"wrong"})).await;
        assert_eq!(
            host_request(&mut events, "closeFlow").await.1["flowId"],
            host["flowId"]
        );
    });
    assert_eq!(result["result"], json!({"status":"failed"}));
}

#[tokio::test]
async fn flow_host_close_cancels_and_provider_withdrawal_fails() {
    let (f, bus) = flows_fixture(true, false).await;
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    let (result, ()) = tokio::join!(start(&f, &session, json!({"item":1})), async {
        let (id, host) = host_request(&mut events, "openFlow").await;
        assert!(
            f.api
                .plugin_host
                .capability_host
                .requests
                .complete(id, json!({"cancelled":true}))
        );
        assert_eq!(
            host_request(&mut events, "closeFlow").await.1["flowId"],
            host["flowId"]
        );
    });
    assert_eq!(result["result"], json!({"status":"cancelled"}));

    let (result, ()) = tokio::join!(start(&f, &session, json!({"item":1})), async {
        let (_, host) = host_request(&mut events, "openFlow").await;
        let mut raw = f.catalog.lock().unwrap().clone();
        raw["plugins"].as_array_mut().unwrap().pop();
        let catalog = serde_json::from_value(raw).unwrap();
        f.api.reconcile_bundle_sessions(&catalog);
        assert_eq!(
            host_request(&mut events, "closeFlow").await.1["flowId"],
            host["flowId"]
        );
    });
    assert_eq!(result["result"], json!({"status":"failed"}));
}

#[tokio::test]
async fn declared_flow_uses_the_same_modal_and_binds_a_continuation() {
    let (f, bus) = flows_fixture(true, false).await;
    let mut events = bus.subscribe();
    let action = |plugin: &str, page: &str, name: &str, flow_id: Option<&Value>| {
        json!({
            "page":{"pluginId":plugin,"page":page}, "actionId":name,
            "platform":"web", "locale":"en", "userGesture":true, "flowId":flow_id,
        })
    };
    let caller = f
        .api
        .invoke_plugin_action(action(PLUGIN, CALLER_PAGE, "start", None));
    let host = async {
        let (_, host) = host_request(&mut events, "openFlow").await;
        assert_eq!(host["arguments"]["input"], json!({"item":7}));
        let incorrect = f
            .api
            .invoke_plugin_action(action(PROVIDER, ENTRY, "finish", None))
            .await;
        assert_eq!(
            incorrect.unwrap_err().code(),
            Some(ErrorCode::PermissionDenied)
        );
        let view = f
            .api
            .plugin_page(json!({
                "pluginId":PROVIDER, "page":ENTRY, "platform":"web", "flowId":host["flowId"],
                "arguments":{"input":{"item":"discard this"}},
            }))
            .await
            .unwrap();
        assert_eq!(view["data"]["input"], json!({"item":7}));
        let done = f
            .api
            .invoke_plugin_action(action(PROVIDER, ENTRY, "finish", Some(&host["flowId"])))
            .await
            .unwrap();
        assert_eq!(done["kind"], "flowComplete");
        assert_eq!(
            host_request(&mut events, "closeFlow").await.1["flowId"],
            host["flowId"]
        );
    };
    let (result, ()) = tokio::join!(caller, host);
    let result = result.unwrap();
    assert_eq!(result["kind"], "flow");
    assert_eq!(
        result["result"],
        json!({"status":"completed","output":{"value":"ok"}})
    );
    assert_eq!(result["next"]["payload"], json!({"previous":"ok"}));
}

#[tokio::test]
async fn successful_operation_continues_through_an_aliased_flow_and_binds_the_result_page() {
    let (f, bus) = flows_fixture(true, false).await;
    let mut events = bus.subscribe();
    f.catalog.lock().unwrap()["plugins"][0]["extensions"]["contributions"][0]["schema"]["actions"] = json!([{
        "id":"submit", "label":"Submit",
        "target":{"kind":"operation", "operation":"example.poll.move"},
        "continuation":{
            "pluginId":ALIAS, "flow":FLOW, "input":{"item":"/item"},
            "next":{"page":CALLER_PAGE, "run":"submit", "input":{"original":"/operation/item","receipt":"/output/value"}}
        }
    }]);
    let press = || {
        f.api.invoke_plugin_action(json!({
            "page":{"pluginId":PLUGIN,"page":CALLER_PAGE}, "actionId":"submit",
            "platform":"web", "locale":"en", "userGesture":true, "conversationId":"conversation-1",
        }))
    };
    f.answer(
        "example.poll.move",
        vec![json!({"item":13}), json!({"item":14})],
    );
    let host = async {
        let (_, request) = host_request(&mut events, "openFlow").await;
        assert_eq!(request["pluginId"], PROVIDER);
        assert_eq!(request["arguments"]["input"], json!({"item":13}));
        let completion = f
            .api
            .invoke_plugin_action(json!({
                "page":{"pluginId":PROVIDER,"page":ENTRY}, "actionId":"finish",
                "platform":"web", "userGesture":true, "flowId":request["flowId"],
                "conversationId":request["conversationId"],
            }))
            .await
            .unwrap();
        assert_eq!(completion["kind"], "flowComplete");
        assert_eq!(
            host_request(&mut events, "closeFlow").await.1["flowId"],
            request["flowId"]
        );
    };
    let (outcome, ()) = tokio::join!(press(), host);
    assert_eq!(
        outcome.unwrap(),
        json!({
            "kind":"flow", "result":{"status":"completed","output":{"value":"ok"}},
            "next":{"kind":"host", "target":{"kind":"page","pluginId":PLUGIN,"page":CALLER_PAGE},
                    "payload":{"original":13,"receipt":"ok"}, "run":"submit", "conversationId":"conversation-1"}
        })
    );

    let (outcome, ()) = tokio::join!(press(), async {
        let (id, request) = host_request(&mut events, "openFlow").await;
        assert_eq!(request["arguments"]["input"], json!({"item":14}));
        assert!(
            f.api
                .plugin_host
                .capability_host
                .requests
                .complete(id, json!({"cancelled":true}))
        );
        assert_eq!(
            host_request(&mut events, "closeFlow").await.1["flowId"],
            request["flowId"]
        );
    });
    assert_eq!(
        outcome.unwrap(),
        json!({"kind":"flow", "result":{"status":"cancelled"}})
    );
    assert_eq!(f.calls_to("example.poll.move").len(), 2);
}

#[tokio::test]
async fn interrupted_flow_replays_cancelled_once_after_the_caller_subscribes() {
    #[cfg(feature = "storage-sqlite")]
    let path = std::env::temp_dir().join(format!("flare-flow-records-{}.db", uuid::Uuid::new_v4()));
    #[cfg(feature = "storage-sqlite")]
    let open_records = || async {
        use crate::extension::records::RecordBackend;
        use crate::sqlite_test_adapter::extension_records::SqliteExtensionRecords;
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

        let pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        Some(Arc::new(SqliteExtensionRecords::open(pool).await.unwrap()) as Arc<dyn RecordBackend>)
    };
    #[cfg(not(feature = "storage-sqlite"))]
    let storage =
        crate::infrastructure::persistence::in_memory_empty_im_provider().extension_records;
    #[cfg(not(feature = "storage-sqlite"))]
    let open_records = || async { storage.clone() };

    let (mut f, bus) = flows_fixture(true, false).await;
    f.api = f.api.clone().with_catalog_records(open_records().await);
    let mut events = bus.subscribe();
    let session = greeted(&f).await;
    let mut in_progress = Box::pin(start(&f, &session, json!({"item":1})));
    tokio::select! {
        premature = &mut in_progress => panic!("flow answered before entering the modal: {premature}"),
        _ = host_request(&mut events, "openFlow") => {}
    }
    drop(in_progress);
    drop(f);

    let (mut resumed, bus) = flows_fixture(true, false).await;
    resumed.api = resumed
        .api
        .clone()
        .with_catalog_records(open_records().await);
    let mut events = bus.subscribe();
    let session = greeted(&resumed).await;
    assert!(events.try_recv().is_err());
    let topics = json!({"topics":["flow.result"]});
    flow_bridge(
        &resumed,
        &session,
        "sub",
        "events.subscribe",
        topics.clone(),
    )
    .await;
    let event = tokio::time::timeout(Duration::from_secs(4), events.recv())
        .await
        .unwrap()
        .unwrap();
    let SdkEvent::Plugin(PluginEvent::Bundle {
        session_id,
        envelope: Some(envelope),
        close: None,
    }) = event
    else {
        panic!("expected recovered journey event");
    };
    assert_eq!(session_id, session);
    let envelope: Value = serde_json::from_str(&envelope).unwrap();
    assert_eq!(envelope["event"], "flow.result");
    assert_eq!(envelope["payload"], json!({"status":"cancelled"}));
    flow_bridge(&resumed, &session, "again", "events.subscribe", topics).await;
    assert!(events.try_recv().is_err());
    #[cfg(feature = "storage-sqlite")]
    {
        drop(resumed);
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn flow_nesting_rejects_cycles_and_a_fourth_layer() {
    let flows = FlowSessions::default();
    let page = FlowPage {
        app: "201".into(),
        viewer: "u1".into(),
        plugin: PROVIDER.into(),
        page: ENTRY.into(),
        conversation: None,
    };
    let begin = |id: &str, parent: Option<&str>, name: &str| {
        flows.begin(
            id,
            FlowCaller {
                page: page.clone(),
                parent: parent.map(str::to_owned),
                bundle_session: None,
                recovery_key: None,
                locale: "en".into(),
            },
            FlowEntry {
                page: page.clone(),
                provider_version: "0.2.0".into(),
                flow: name.into(),
                platform: ClientPlatform::Web,
                input: Value::Null,
                output_schema: json!(true),
            },
        )
    };
    let first = begin("one", None, "flow.one");
    assert!(first.is_some());
    assert!(begin("cycle", Some("one"), "flow.one").is_none());
    let second = begin("two", Some("one"), "flow.two");
    assert!(second.is_some());
    let third = begin("three", Some("two"), "flow.three");
    assert!(third.is_some());
    assert!(begin("four", Some("three"), "flow.four").is_none());
}
