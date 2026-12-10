use super::*;
use crate::error::ErrorCode;
use crate::events::{EventBus, EventReceiver, PluginEvent, SdkEvent};

const PAGE: &str = "example.poll.board";
const CHALLENGE: &str = "example.poll.challenge";
const COMPLETE: &str = "example.poll.finish";

async fn declared_fixture() -> (Fixture, EventBus) {
    let (mut fixture, _) = fixture(&archive(16)).await;
    let mut profile = fixture.api.plugin_host.profile().unwrap();
    profile.native_allowlist.insert("reauthenticate".into());
    fixture.api.plugin_host.set(profile);
    {
        let mut catalog = fixture.catalog.lock().unwrap();
        let plugin = &mut catalog["plugins"][0];
        plugin["extensions"]["nativeCapabilities"] = json!(["reauthenticate"]);
        plugin["operations"] = json!([CHALLENGE, COMPLETE]);
        plugin["queryOperations"] = json!([]);
        plugin["transientOperations"] = json!([CHALLENGE, COMPLETE]);
        let page = &mut plugin["extensions"]["contributions"][0];
        page["schema"]["inputs"] = json!([
            {"id":"privateValue","kind":"text","label":"Value","required":true},
        ]);
        page["schema"]["actions"] = json!([{
            "id":"verify","label":"Verify","target":{"kind":"native","capability":"reauthenticate"},
            "input":{"action":"/action","challengeOperation":"/challengeOperation",
                "completeOperation":"/completeOperation","expectedRevision":"/expectedRevision",
                "purpose":"/purpose","reference":"/reference"},
            "form":["privateValue"]
        }]);
        let mut card = page.clone();
        card["kind"] = json!("message-content");
        card["id"] = json!("example.poll.card");
        for key in ["bundle", "variant"] {
            card.as_object_mut().unwrap().remove(key);
        }
        plugin["extensions"]["contributions"]
            .as_array_mut()
            .unwrap()
            .push(card);
    }
    fixture.answer(CHALLENGE, vec![json!({"challengeId":"fixture-challenge"})]);
    fixture.answer(COMPLETE, vec![json!({"done":true})]);
    let bus = EventBus::new();
    fixture.api.bus = Some(bus.clone());
    (fixture, bus)
}

fn action_request() -> Value {
    json!({
        "page":{"pluginId":PLUGIN,"page":PAGE},"platform":"web","actionId":"verify",
        "userGesture":true, "conversationId":"conversation-1",
        "data":{"action":"change","challengeOperation":CHALLENGE,"completeOperation":COMPLETE,
            "expectedRevision":"5","purpose":"sample","reference":"fixture-reference"},
        "formValues":{"privateValue":"fixture-form"},
    })
}

async fn host_request(events: &mut EventReceiver) -> (u64, Value) {
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            if let SdkEvent::Plugin(PluginEvent::CapabilityRequest {
                request_id,
                method,
                request,
            }) = events.recv().await.unwrap()
            {
                assert_eq!(method, "reauthenticate");
                return (request_id, request);
            }
        }
    })
    .await
    .unwrap()
}

fn complete_host(f: &Fixture, id: u64, answer: Value) {
    assert!(
        f.api
            .plugin_host
            .capability_host
            .requests
            .complete(id, answer)
    );
}

fn proof() -> Value {
    json!({"completion":{"challengeId":"fixture-challenge","expectedRevision":"5","proof":"fixture-proof"}})
}

#[tokio::test]
async fn declared_reauthentication_uses_the_host_event_and_returns_an_operation() {
    let (f, bus) = declared_fixture().await;
    let mut events = bus.subscribe();
    let mut page_action = action_request();
    let mut card_action = page_action.clone();
    card_action.as_object_mut().unwrap().remove("page");
    card_action["message"] = json!({
        "pluginId":PLUGIN,"contributionId":"example.poll.card","schemaVersion":1,
        "summary":"Fixture","payload":card_action.as_object_mut().unwrap().remove("data").unwrap()
    });
    // Invalid form data never gets as far as the challenge.
    page_action["formValues"] = json!({});
    assert_eq!(
        f.api.invoke_plugin_action(page_action).await.unwrap()["kind"],
        "formErrors"
    );
    assert!(f.calls_to(CHALLENGE).is_empty());

    for action in [action_request(), card_action] {
        let (result, ()) = tokio::join!(f.api.invoke_plugin_action(action), async {
            let (id, request) = host_request(&mut events).await;
            assert_eq!(
                request,
                json!({
                    "pluginId":PLUGIN,"action":"change","purpose":"sample",
                    "challengeOperation":CHALLENGE,"completeOperation":COMPLETE,
                    "expectedRevision":"5","challenge":{"challengeId":"fixture-challenge"}
                })
            );
            complete_host(&f, id, proof());
        });
        let result = result.unwrap();
        assert_eq!(result["kind"], "operation");
        assert_eq!(result["response"]["success"], true);
        assert_eq!(result["response"]["capabilityId"], COMPLETE);
        assert_eq!(result["response"]["data"], json!({"done":true}));
        for private in ["fixture-form", "fixture-proof", "fixture-challenge"] {
            assert!(!result.to_string().contains(private));
        }
    }
    let calls = f.calls_to(CHALLENGE);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|call| call["payload"] == json!({"action":"change"}))
    );
    let calls = f.calls_to(COMPLETE);
    assert_eq!(calls.len(), 2);
    for call in calls {
        assert_eq!(call["expectedUserId"], "u1");
        assert_eq!(call["expectedAppId"], "201");
        assert_eq!(call["conversationId"], "conversation-1");
        assert_eq!(
            call["payload"],
            json!({
                "challengeId":"fixture-challenge","expectedRevision":"5","proof":"fixture-proof",
                "reference":"fixture-reference","privateValue":"fixture-form",
            })
        );
    }
}

#[tokio::test]
async fn declared_reauthentication_rechecks_both_transient_grants() {
    let (f, bus) = declared_fixture().await;
    let mut events = bus.subscribe();
    for remaining in [CHALLENGE, COMPLETE] {
        f.catalog.lock().unwrap()["plugins"][0]["transientOperations"] = json!([remaining]);
        let denied = f
            .api
            .invoke_plugin_action(action_request())
            .await
            .unwrap_err();
        assert_eq!(denied.code(), Some(ErrorCode::PermissionDenied));
    }
    assert!(f.calls_to(CHALLENGE).is_empty());
    assert!(events.try_recv().is_err());
    f.catalog.lock().unwrap()["plugins"][0]["transientOperations"] = json!([CHALLENGE, COMPLETE]);
    let (result, ()) = tokio::join!(f.api.invoke_plugin_action(action_request()), async {
        let (id, _) = host_request(&mut events).await;
        f.catalog.lock().unwrap()["plugins"][0]["transientOperations"] = json!([CHALLENGE]);
        complete_host(&f, id, proof());
    });
    assert_eq!(
        result.unwrap_err().code(),
        Some(ErrorCode::PermissionDenied)
    );
    assert_eq!(f.calls_to(CHALLENGE).len(), 1);
    assert!(f.calls_to(COMPLETE).is_empty());
}

#[tokio::test]
async fn declared_reauthentication_cancels_and_refuses_an_overwritten_or_invalid_completion() {
    let (f, bus) = declared_fixture().await;
    let mut events = bus.subscribe();
    let (result, ()) = tokio::join!(f.api.invoke_plugin_action(action_request()), async {
        let (id, _) = host_request(&mut events).await;
        complete_host(&f, id, json!({"cancelled":true}));
    });
    assert_eq!(result.unwrap(), json!({"kind":"cancelled"}));
    for (key, value) in [
        ("privateValue", json!("overwrite")),
        ("expectedRevision", json!("6")),
        ("nested", json!({"commandId":"disallowed"})),
    ] {
        let mut answer = proof();
        answer["completion"][key] = value;
        let (result, ()) = tokio::join!(f.api.invoke_plugin_action(action_request()), async {
            let (id, _) = host_request(&mut events).await;
            complete_host(&f, id, answer);
        });
        assert_eq!(
            result.unwrap_err().code(),
            Some(ErrorCode::InvalidParameter)
        );
    }
    assert!(f.calls_to(COMPLETE).is_empty());
}

#[tokio::test]
async fn reauthentication_cannot_be_opened_via_generic_native_capability_dispatch() {
    let (f, bus) = declared_fixture().await;
    let mut events = bus.subscribe();
    let error = f
        .api
        .plugin_capability_invoke(json!({
            "pluginId":PLUGIN,"capability":"reauthenticate","platform":"web","userGesture":true
        }))
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(ErrorCode::PermissionDenied));
    assert!(events.try_recv().is_err());
    assert!(f.calls_to(CHALLENGE).is_empty());
}
