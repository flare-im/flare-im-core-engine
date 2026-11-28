use super::*;

const DIGEST: &str = "abababababababababababababababababababababababababababababababab";

fn catalog(version: &str, sha256: &str, bundle_on_page: bool, entry: bool) -> UiCatalog {
    let mut page = json!({"kind": "page", "id": "example.board.page", "schemaVersion": 1,
            "requiredPermissions": [],
            "schema": {"title": "Board", "fields": [], "actions": []}});
    if bundle_on_page {
        page["bundle"] = json!({"id": "board", "route": "/"});
        page["variant"] = json!("board");
    }
    let mut contributions = vec![page];
    if entry {
        contributions.push(json!({"kind": "account-entry", "id": "example.board.entry",
                "schemaVersion": 1, "requiredPermissions": [],
                "schema": {"title": "Board", "fields": [], "actions": [{"id": "open",
                    "label": "Open", "target": {"kind": "page", "page": "example.board.page"}}]}}));
    }
    serde_json::from_value(json!({
        "tenantId": "t1", "version": 3, "validUntilMs": 1,
        "plugins": [{
            "pluginId": "example.board", "version": version, "manifestDigest": "sha256:00",
            "grantRevision": 1,
            "extensions": {"platforms": ["web"], "contributions": contributions,
                "webBundles": [{"id": "board", "sha256": sha256, "size": 10, "bridge": 1,
                    "urls": ["https://m.example.com/b.fwb"]}]},
            "operations": []
        }],
        "unavailable": []
    }))
    .unwrap()
}

fn context() -> SessionContext {
    SessionContext {
        tenant_id: "t1".into(),
        viewer: "u1".into(),
        plugin_id: "example.board".into(),
        plugin_version: "1.0.0".into(),
        contribution_id: "example.board.page".into(),
        route: "/".into(),
        bundle_id: "board".into(),
        sha256: DIGEST.into(),
        conversation_id: Some("c1".into()),
        message_id: None,
    }
}

#[test]
fn an_open_page_is_revoked_when_the_catalog_stops_serving_its_bundle() {
    let ctx = context();
    assert_eq!(
        revocation(&ctx, &catalog("1.0.0", DIGEST, true, false)),
        None
    );
    // Withdrawn: Core selects the declarative variant, no bundle listed.
    let mut withdrawn = catalog("1.0.0", DIGEST, false, false);
    withdrawn.plugins[0].extensions.web_bundles.clear();
    assert_eq!(revocation(&ctx, &withdrawn), Some(RevokeReason::Withdrawn));
    // The contribution no longer opens it.
    assert_eq!(
        revocation(&ctx, &catalog("1.0.0", DIGEST, false, false)),
        Some(RevokeReason::Withdrawn)
    );
    // Other bytes under the same id, or another plugin version.
    assert_eq!(
        revocation(&ctx, &catalog("1.0.0", &"cd".repeat(32), true, false)),
        Some(RevokeReason::Replaced)
    );
    assert_eq!(
        revocation(&ctx, &catalog("1.1.0", DIGEST, true, false)),
        Some(RevokeReason::Replaced)
    );
    // The plugin left the catalog (disabled or suspended for the tenant).
    let mut gone = catalog("1.0.0", DIGEST, true, false);
    gone.plugins.clear();
    assert_eq!(revocation(&ctx, &gone), Some(RevokeReason::Disabled));
}

#[test]
fn digests_and_prefetch_follow_the_catalog() {
    let with_entry = catalog("1.0.0", DIGEST, true, true);
    assert_eq!(referenced_digests(&with_entry), [DIGEST.to_owned()].into());
    let candidates = prefetch_candidates(&with_entry);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].0, "example.board");
    assert!(prefetch_candidates(&catalog("1.0.0", DIGEST, true, false)).is_empty());
}

#[test]
fn host_events_are_typed_and_engine_topics_are_not_the_hosts() {
    assert!(host_event("theme.changed", &json!({"mode": "dark", "tokens": {}})).is_some());
    assert!(host_event("theme.changed", &json!({"mode": "sepia"})).is_none());
    assert!(host_event("visibility.changed", &json!({"visible": false})).is_some());
    assert!(host_event("lifecycle.revoked", &json!({"reason": "withdrawn"})).is_none());
    assert!(host_event("catalog.changed", &json!({})).is_none());
    assert!(host_event("other", &json!({})).is_none());
}

#[test]
fn entity_state_goes_to_the_plugins_pages_in_the_same_conversation() {
    let state = SharedState {
        entity: "task-1".into(),
        version: 4,
        values: serde_json::from_value(json!({"done": true})).unwrap(),
    };
    let event = entity_state(&context(), "example.board", "c1", &state).unwrap();
    assert_eq!(
        event.payload,
        Some(json!({"entity": "task-1", "version": 4, "values": {"done": true}}))
    );
    assert!(entity_state(&context(), "example.other", "c1", &state).is_none());
    assert!(entity_state(&context(), "example.board", "c2", &state).is_none());
}
