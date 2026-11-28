use super::*;

fn addresses() -> CoreEndpoints {
    CoreEndpoints {
        base_url: "https://IM.example.org:443/".into(),
        websocket_url: "wss://IM.example.org:443/gateway".into(),
        quic_url: Some("quic://IM.example.org:8443".into()),
        media_base_url: None,
        service_base_urls: BTreeMap::from([(
            "ext.example".into(),
            "https://Svc.example.org/api/".into(),
        )]),
    }
}

#[test]
fn validates_complete_group_and_rejects_ambiguous_urls() {
    let valid = addresses().validate(false).unwrap();
    assert_eq!(valid.base_url, "https://im.example.org");
    assert_eq!(
        valid.service_base_urls["ext.example"],
        "https://svc.example.org/api"
    );
    for (namespace, url) in [("Bad", "https://svc.example.org"), ("ext.ok", "ftp://x")] {
        let mut invalid = addresses();
        invalid.service_base_urls = BTreeMap::from([(namespace.into(), url.into())]);
        assert!(invalid.validate(false).is_err(), "{namespace} {url}");
    }
    for invalid in [
        "http://im.example.org",
        "https://user@im.example.org",
        "https://im.example.org/#x",
    ] {
        assert!(
            CoreEndpoints {
                base_url: invalid.into(),
                ..addresses()
            }
            .validate(false)
            .is_err()
        );
    }
    assert!(
        CoreEndpoints {
            websocket_url: "".into(),
            ..addresses()
        }
        .validate(true)
        .is_err()
    );
}
