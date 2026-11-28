use super::*;

#[test]
fn session_needs_explicit_trust_and_bases_are_canonical() {
    let session = ServiceRoute {
        credential: RouteCredential::Session,
        ..Default::default()
    };
    assert!(session.clone().validate("ext.sso", false).is_err());
    let trusted = ServiceRoute {
        trust_session: true,
        base_url: Some("https://SSO.example/".into()),
        pins: vec!["sha256/AAAA".into()],
        ..session
    }
    .validate("ext.sso", false)
    .unwrap();
    assert_eq!(trusted.base_url.as_deref(), Some("https://sso.example"));
    assert_eq!(trusted.pins, ["sha256/AAAA"]);
    assert!(
        ServiceRoute {
            trust_session: true,
            ..Default::default()
        }
        .validate("ext.maps", false)
        .is_err()
    );
    assert!(ServiceRoute::default().validate("Ext", false).is_err());
}
