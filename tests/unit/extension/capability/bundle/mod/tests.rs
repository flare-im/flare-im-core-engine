use super::*;

#[test]
fn the_plugin_key_is_per_tenant_and_plugin_and_host_safe() {
    let key = plugin_key("t1", "example.board");
    assert_eq!(key.len(), PLUGIN_KEY_LEN);
    assert!(
        key.bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    );
    assert_eq!(key, plugin_key("t1", "example.board"), "stable");
    assert_ne!(key, plugin_key("t2", "example.board"), "per tenant");
    assert_ne!(key, plugin_key("t1", "example.other"), "per plugin");
    // The separator keeps `a:bc` and `ab:c` apart.
    assert_ne!(plugin_key("a", "bc"), plugin_key("ab", "c"));
}

#[test]
fn origins_follow_the_platform_and_web_is_opaque() {
    let key = plugin_key("t1", "p");
    assert_eq!(
        bundle_origin(ClientPlatform::Android, &key),
        format!("https://{key}.plugin.flare.invalid")
    );
    assert_eq!(
        bundle_origin(ClientPlatform::Ios, &key),
        format!("flare-plugin://{key}")
    );
    assert_eq!(
        bundle_origin(ClientPlatform::Tauri, &key),
        format!("flare-plugin://{key}")
    );
    assert_eq!(bundle_origin(ClientPlatform::Web, &key), "null");
}

#[test]
fn the_policy_forbids_network_frames_and_eval() {
    let csp = content_security_policy("flare-plugin://k", "'none'");
    for directive in [
        "default-src 'none'",
        "connect-src 'none'",
        "frame-src 'none'",
        "worker-src 'none'",
        "object-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
        "script-src flare-plugin://k;",
    ] {
        assert!(csp.contains(directive), "{directive}");
    }
    assert!(!csp.contains("unsafe-eval"));
    assert!(!csp.contains("script-src 'unsafe-inline'"));
    assert_eq!(
        https_origin_of("https://sandbox.example.com:8443/b/abc/").as_deref(),
        Some("https://sandbox.example.com:8443")
    );
    assert_eq!(https_origin_of("http://x/"), None);
}
