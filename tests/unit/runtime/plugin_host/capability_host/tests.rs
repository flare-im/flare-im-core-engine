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
    assert_eq!(waiting.await.unwrap(), Some(answer));
    assert!(!requests.complete(request_id, json!({})), "answered once");
}

#[tokio::test]
async fn without_a_listener_the_request_is_unavailable_at_once() {
    let requests = Arc::new(CapabilityHostRequests::default());
    assert_eq!(
        requests.ask(&EventBus::new(), "consent", json!({})).await,
        None
    );
    assert!(requests.pending.lock().unwrap().is_empty());
}

impl PaymentContinuations {
    pub fn len(&self) -> usize {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}
