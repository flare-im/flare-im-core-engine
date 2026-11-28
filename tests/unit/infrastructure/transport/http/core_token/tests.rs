use super::core_token::{CoreTokenConfig, generate_core_token};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;

fn decode_payload(token: &str) -> serde_json::Value {
    let payload = token.split('.').nth(1).expect("jwt payload");
    let bytes = B64.decode(payload).expect("base64 payload");
    serde_json::from_slice(&bytes).expect("json payload")
}

#[test]
fn generates_hs256_jwt_with_gateway_claims() {
    let token = generate_core_token(&CoreTokenConfig {
        secret: "gateway-secret".to_string(),
        issuer: "flare-im-core".to_string(),
        user_id: "alice".to_string(),
        ttl_secs: 3600,
        device_id: None,
        tenant_id: Some("0".to_string()),
    })
    .expect("token");
    assert_eq!(token.matches('.').count(), 2);
    let payload = decode_payload(&token);
    assert_eq!(payload["sub"], "alice");
    assert_eq!(payload["iss"], "flare-im-core");
    assert_eq!(payload["tenant_id"], "0");
    assert!(payload["exp"].as_u64().unwrap() > payload["iat"].as_u64().unwrap());
}

#[test]
fn omits_optional_claims_when_absent() {
    let token = generate_core_token(&CoreTokenConfig {
        secret: "secret".to_string(),
        issuer: "issuer".to_string(),
        user_id: "bob".to_string(),
        ttl_secs: 120,
        device_id: None,
        tenant_id: None,
    })
    .expect("token");
    let payload = decode_payload(&token);
    assert!(payload.get("tenant_id").is_none());
    assert!(payload.get("device_id").is_none());
}

#[test]
fn rejects_missing_signing_config() {
    let err = generate_core_token(&CoreTokenConfig {
        secret: " ".to_string(),
        issuer: "issuer".to_string(),
        user_id: "alice".to_string(),
        ttl_secs: 3600,
        device_id: None,
        tenant_id: None,
    })
    .expect_err("secret must be explicit");

    assert_eq!(
        err.code(),
        Some(crate::error::ErrorCode::ConfigurationError)
    );
}
