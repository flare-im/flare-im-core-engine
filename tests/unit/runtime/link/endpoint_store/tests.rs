use super::*;

fn addresses() -> CoreEndpoints {
    CoreEndpoints {
        base_url: "https://IM.example.org:443/".into(),
        websocket_url: "wss://IM.example.org:443/gateway".into(),
        quic_url: Some("quic://IM.example.org:8443".into()),
        media_base_url: None,
        service_base_urls: Default::default(),
    }
}

#[test]
fn replaces_an_immutable_group_as_one_revision() {
    let endpoints = addresses().validate(false).unwrap();
    let store = EndpointStore::new(endpoints.clone(), false);
    let in_flight = store.snapshot();
    assert_eq!(
        store.replace(endpoints.clone()).unwrap(),
        EndpointUpdate {
            revision: 1,
            changed: false
        }
    );
    let next = CoreEndpoints {
        quic_url: None,
        ..endpoints
    };
    assert_eq!(
        store.replace(next).unwrap(),
        EndpointUpdate {
            revision: 2,
            changed: true
        }
    );
    assert!(store.snapshot().endpoints.quic_url.is_none());
    assert!(in_flight.endpoints.quic_url.is_some());
}
