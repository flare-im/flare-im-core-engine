use super::*;

#[test]
fn issued_token_parses_refresh_token_camelcase() {
    let raw = r#"{"token":"a.b.c","expiresAt":123,"userId":"u","refreshToken":"r.r.r","refreshExpiresAt":456}"#;
    let issued: IssuedAccessToken = serde_json::from_str(raw).unwrap();
    assert_eq!(issued.refresh_token.as_deref(), Some("r.r.r"));
    assert_eq!(issued.refresh_expires_at, Some(456));
}

#[test]
fn issued_token_without_refresh_is_backward_compatible() {
    let raw = r#"{"token":"a.b.c","expiresAt":123,"userId":"u"}"#;
    let issued: IssuedAccessToken = serde_json::from_str(raw).unwrap();
    assert_eq!(issued.refresh_token, None);
}

#[test]
fn refresh_follows_the_issue_path() {
    let p = AccessTokenIssuer::new(
        HttpClient::new(""),
        crate::domain::config::SdkAuthConfig::DEFAULT_TOKEN_PATH,
        None,
        None,
    );
    assert_eq!(p.issue_path(), "/api/v1/auth/tokens");
    assert_eq!(p.refresh_path(), "/api/v1/auth/tokens/refresh");
}

#[test]
fn jwt_exp_is_read_from_payload() {
    let token = crate::infrastructure::transport::http::core_token::generate_core_token(
        &crate::infrastructure::transport::http::core_token::CoreTokenConfig {
            secret: "a-strong-shared-secret-with-more-than-32-bytes!".into(),
            issuer: "flare-im-core".into(),
            user_id: "u".into(),
            ttl_secs: 3600,
            device_id: None,
            tenant_id: None,
        },
    )
    .unwrap();
    let exp = jwt_exp_secs(&token).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!(exp >= now + 3500 && exp <= now + 3600);
    assert_eq!(jwt_exp_secs("not-a-jwt"), None);
}

#[test]
fn envelope_errors_map_to_authentication_failed() {
    let err = unwrap_envelope(
        "issue",
        Envelope {
            code: 401,
            data: None,
            reason: Some("UNAUTHORIZED".into()),
            message: None,
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::AuthenticationFailed));
}
