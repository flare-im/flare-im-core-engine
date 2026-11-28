use super::*;
use crate::infrastructure::transport::http::core_token::{CoreTokenConfig, generate_core_token};

fn token(ttl_secs: u64) -> String {
    generate_core_token(&CoreTokenConfig {
        secret: "a-strong-shared-secret-with-more-than-32-bytes!".into(),
        issuer: "flare-im-core".into(),
        user_id: "u".into(),
        ttl_secs,
        device_id: None,
        tenant_id: None,
    })
    .unwrap()
}

#[test]
fn needs_refresh_only_inside_the_lead_window() {
    let clock = crate::runtime::link::server_clock::ServerClock::new();
    // generate_core_token 把 ttl 抬到至少 60s：60s 内到期 + 30s 提前量 = 不该刷；提前量 120s 就该刷。
    assert!(!token_needs_refresh(&token(60), 30, &clock));
    assert!(token_needs_refresh(&token(60), 120, &clock));
    assert!(
        !token_needs_refresh("garbage", 120, &clock),
        "读不出 exp 不能误判成要刷"
    );
}

/// A token the server issued with `exp` fifteen minutes after its own now.
fn server_issued_token(
    clock: &crate::runtime::link::server_clock::ServerClock,
    ttl_secs: u64,
) -> String {
    use base64::Engine as _;
    let payload = serde_json::json!({ "sub": "u", "exp": clock.now_secs() + ttl_secs });
    let encode = |bytes: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    format!(
        "{}.{}.sig",
        encode(br#"{"alg":"HS256","typ":"JWT"}"#),
        encode(payload.to_string().as_bytes())
    )
}

/// The token's `exp` is the server's clock. A device clock twenty minutes
/// ahead of the server must not see a fresh fifteen-minute token as
/// expired (refreshing it again every few seconds), and one twenty
/// minutes behind must still refresh it on time.
#[test]
fn token_expiry_is_judged_on_the_server_clock() {
    for ahead_secs in [20 * 60_i64, -20 * 60] {
        let clock = crate::runtime::link::server_clock::test_support::clock_with_device_ahead_by(
            ahead_secs * 1000,
        );
        let token = server_issued_token(&clock, 15 * 60);
        assert!(
            !token_needs_refresh(&token, 30, &clock),
            "fresh token, device ahead by {ahead_secs}s"
        );
        let wait = token_refresh_wait_secs(&token, 60, &clock);
        assert!(
            (15 * 60 - 60 - 2..=15 * 60 - 60).contains(&wait),
            "refresh one lead before exp, device ahead by {ahead_secs}s: waits {wait}s"
        );
    }
}
