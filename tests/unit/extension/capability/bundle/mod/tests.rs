use super::*;

#[test]
fn the_plugin_key_is_per_app_and_plugin_and_host_safe() {
    let key = plugin_key("t1", "example.board");
    assert_eq!(key.len(), PLUGIN_KEY_LEN);
    assert!(
        key.bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    );
    assert_eq!(key, plugin_key("t1", "example.board"), "stable");
    assert_ne!(key, plugin_key("t2", "example.board"), "per app");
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

#[test]
fn manifest_cache_is_bounded_lru_by_sha256() {
    let cache = BundleManifestCache::default();
    let manifest_of = |id: &str| BundleManifest {
        id: id.into(),
        entry: "index.html".into(),
        bridge: 1,
        permissions: Default::default(),
        operations: Default::default(),
        flows: Default::default(),
        uploads: Default::default(),
        capabilities: Default::default(),
        locales: vec!["en".into()],
    };
    for i in 0..BUNDLE_MANIFEST_CACHE_CAPACITY {
        cache.insert(format!("{i:064x}"), manifest_of(&format!("b-{i}")));
    }
    assert_eq!(cache.len(), BUNDLE_MANIFEST_CACHE_CAPACITY);
    // Touch entry 0 so entry 1 becomes least recently used.
    assert_eq!(cache.get(&format!("{:064x}", 0)).unwrap().id, "b-0");
    // Insert one more past capacity: entry 1 must be evicted, entry 0 kept.
    cache.insert(
        format!("{:064x}", BUNDLE_MANIFEST_CACHE_CAPACITY),
        manifest_of("b-new"),
    );
    assert_eq!(cache.len(), BUNDLE_MANIFEST_CACHE_CAPACITY);
    assert!(
        cache.get(&format!("{:064x}", 1)).is_none(),
        "LRU entry evicted"
    );
    assert_eq!(cache.get(&format!("{:064x}", 0)).unwrap().id, "b-0");
    assert_eq!(
        cache
            .get(&format!("{:064x}", BUNDLE_MANIFEST_CACHE_CAPACITY))
            .unwrap()
            .id,
        "b-new"
    );
}
