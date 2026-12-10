use super::*;

#[test]
fn host_results_read_as_done_cancelled_or_unavailable() {
    assert_eq!(
        read_answer::<ConsentDecision>(Some(json!({"decision": "once"})), "decision"),
        CapabilityHostAnswer::Done(ConsentDecision::Once)
    );
    assert_eq!(
        read_answer::<ConsentDecision>(Some(json!({"decision": "always"})), "decision"),
        CapabilityHostAnswer::Done(ConsentDecision::Always)
    );
    assert_eq!(
        read_answer::<ConsentDecision>(Some(json!({"decision": "deny"})), "decision"),
        CapabilityHostAnswer::Done(ConsentDecision::Deny)
    );
    assert_eq!(
        read_answer::<ConsentDecision>(Some(json!({"granted": true})), "decision"),
        CapabilityHostAnswer::Unavailable,
        "only a decision answers the consent question"
    );
    assert_eq!(
        read_answer::<ConsentDecision>(Some(json!({"cancelled": true})), "decision"),
        CapabilityHostAnswer::Cancelled
    );
    assert_eq!(
        read_answer::<ConsentDecision>(Some(json!({"unavailable": true})), "decision"),
        CapabilityHostAnswer::Unavailable
    );
    assert_eq!(
        read_answer::<ConsentDecision>(None, "decision"),
        CapabilityHostAnswer::Unavailable
    );
    assert_eq!(
        read_answer::<LocationFix>(
            Some(json!({"location": {"latitude": 1.0, "longitude": 2.0, "altitude": 3}})),
            "location"
        ),
        CapabilityHostAnswer::Unavailable,
        "unknown fields are refused"
    );
}

#[tokio::test]
async fn a_host_answer_reaches_the_waiting_request_once() {
    let requests = Arc::new(CapabilityHostRequests::default());
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let waiting = {
        let requests = Arc::clone(&requests);
        let bus = bus.clone();
        tokio::spawn(async move {
            requests
                .ask(&bus, "locateOnce", json!({"pluginId": "example.checkin"}))
                .await
        })
    };
    let request_id = loop {
        if let Ok(SdkEvent::Plugin(PluginEvent::CapabilityRequest {
            request_id,
            method,
            request,
        })) = events.recv().await
        {
            assert_eq!(method, "locateOnce");
            assert_eq!(request["pluginId"], "example.checkin");
            break request_id;
        }
    };
    let answer = json!({"location": {"latitude": 1.0, "longitude": 2.0}});
    assert!(requests.complete(request_id, answer.clone()));
    assert_eq!(
        waiting.await.unwrap().as_ref().map(|reply| &reply.0),
        Some(&answer)
    );
    assert!(!requests.complete(request_id, json!({})), "answered once");
}

#[tokio::test]
async fn without_a_listener_the_request_is_unavailable_at_once() {
    let requests = Arc::new(CapabilityHostRequests::default());
    assert!(
        requests
            .ask(&EventBus::new(), "consent", json!({}))
            .await
            .is_none()
    );
    assert!(requests.pending.lock().unwrap().is_empty());
}

#[tokio::test]
async fn protected_file_requests_expire_even_before_waiting_future_is_polled() {
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let requests = Arc::new(CapabilityHostRequests::default());
    let ask = requests.ask_scoped(
        &bus,
        "viewProtected",
        json!({"fileId":"file:one"}),
        Some(ProtectedRead {
            session_id: "session".into(),
            image: Arc::new(ProtectedImage {
                bytes: zeroize::Zeroizing::new(vec![255, 216, 255, 217]),
                content_type: "image/jpeg",
            }),
            context: crate::extension::capability::bundle::broker::SessionContext {
                app_id: "app".into(),
                viewer: "user".into(),
                plugin_id: "example.docs".into(),
                plugin_version: "1.0.0".into(),
                contribution_id: "example.docs.page".into(),
                route: "/".into(),
                bundle_id: "docs".into(),
                sha256: String::new(),
                conversation_id: None,
                message_id: None,
            },
        }),
    );
    let host = async {
        let SdkEvent::Plugin(PluginEvent::CapabilityRequest { request_id, .. }) =
            events.recv().await.unwrap()
        else {
            panic!("expected capability request");
        };
        assert!(requests.protected_read(request_id).is_some());
        requests
            .pending
            .lock()
            .unwrap()
            .get_mut(&request_id)
            .unwrap()
            .expires_at_ms = 0;
        assert!(requests.protected_read(request_id).is_none());
        assert!(requests.complete(request_id, json!({"unavailable":true})));
    };
    let (_, ()) = tokio::join!(ask, host);
}
