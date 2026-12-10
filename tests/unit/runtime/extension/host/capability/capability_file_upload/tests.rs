#[test]
fn an_upload_belongs_to_its_app_viewer_and_plugin_only() {
    use crate::extension::capability::bundle::broker::SessionContext;
    let uploads = crate::runtime::extension::host::PluginUploads::default();
    let owns = |app: &str, user: &str, plugin: &str, file: &str| {
        uploads.owns_readable(
            &SessionContext {
                app_id: app.into(),
                viewer: user.into(),
                plugin_id: plugin.into(),
                plugin_version: String::new(),
                contribution_id: String::new(),
                route: String::new(),
                bundle_id: String::new(),
                sha256: String::new(),
                conversation_id: None,
                message_id: None,
            },
            file,
        )
    };
    uploads.record("t", "alice", "example.docs", "file:1", false);
    assert!(owns("t", "alice", "example.docs", "file:1"));
    assert!(!owns("t", "bob", "example.docs", "file:1"));
    assert!(!owns("t", "alice", "example.other", "file:1"));
    assert!(!owns("u", "alice", "example.docs", "file:1"));
    assert!(!owns("t", "alice", "example.docs", "file:2"));
    // Bounded: the oldest goes first.
    for i in 0..crate::runtime::extension::host::MAX_PLUGIN_UPLOADS {
        uploads.record("t", "alice", "example.docs", &format!("file:n{i}"), false);
    }
    assert!(!owns("t", "alice", "example.docs", "file:1"));
    assert!(owns("t", "alice", "example.docs", "file:n0"));
}

use super::*;

#[test]
fn file_upload_origin_policy_is_shared_and_cannot_forward_credentials_or_fragments() {
    for (base, target) in [
        (
            "https://EXAMPLE.test/",
            "https://example.test:443/private/file?grant=opaque",
        ),
        (
            "http://127.0.0.1:25200/",
            "http://127.0.0.1:25200/private/file?grant=opaque",
        ),
        (
            "http://example.test:80/",
            "http://example.test/private/file?grant=opaque",
        ),
        (
            "http://[::1]:25200/",
            "http://[0:0:0:0:0:0:0:1]:25200/private/file?grant=opaque",
        ),
        (
            "https://example.test/ext/",
            "https://example.test/ext/private/file?grant=opaque",
        ),
    ] {
        assert!(same_private_file_origin(base, target));
    }
    for target in [
        "https://other.test/private/file?grant=opaque",
        "https://example.test.evil.test/private/file?grant=opaque",
        "http://example.test/private/file?grant=opaque",
        "https://example.test:444/private/file?grant=opaque",
        "https://user:password@example.test/private/file?grant=opaque",
        "https://@example.test/private/file?grant=opaque",
        "https://example.test/private/file?grant=opaque#fragment",
        "//example.test/private/file?grant=opaque",
        "https://example.test/private/../file?grant=opaque",
        "https://example.test/private/%2e%2e/file?grant=opaque",
        "https://example.test/private/file?grant=opaque\n",
    ] {
        assert!(!same_private_file_origin("https://example.test/", target));
    }
    for base in [
        "https://user:password@example.test/",
        "https://@example.test/",
        "https://example.test/#fragment",
        "https:example.test",
        "file:///private/",
    ] {
        assert!(!same_private_file_origin(
            base,
            "https://example.test/private/file?grant=opaque"
        ));
    }
    assert!(!same_private_file_origin(
        "ws://example.test/",
        "ws://example.test/private/file?grant=opaque"
    ));
}

#[test]
fn object_upload_grants_are_absolute_bounded_and_unambiguous() {
    let query = format!(
        "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature={}",
        "a".repeat(64)
    );
    assert!(signed_put(&format!("https://host/bucket/file?{query}")));
    for bad in [
        format!("//host/bucket/file?{query}"),
        format!("/bucket/file?{query}"),
        format!("https://host/bucket/%2e%2e/file?{query}"),
        format!("https://host/bucket/file?{query}&X-Amz-Algorithm=AWS4-HMAC-SHA256"),
        format!(
            "https://host/bucket/file?{query}&X-Amz-Signature={}",
            "b".repeat(64)
        ),
        format!(
            "https://host/bucket/file?{query}&ignored={}",
            "a".repeat(8192)
        ),
        "https://host/bucket/file?grant=old".into(),
        "https://host/bucket/file?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=short".into(),
    ] {
        assert!(!signed_put(&bad));
    }
}

#[test]
fn upload_request_and_intermediate_response_are_strict_typed_envelopes() {
    let good = json!({"page":{"pluginId":"example.plugin","page":"example.plugin.form"},
            "inputId":"attachment","platform":"web","fileName":"receipt.png","contentType":"image/png",
            "bytes":[0,128,255],"commandId":"upload-1"});
    assert!(
        crate::domain::content::policy::json::from_value::<PluginFileUploadRequest>(good.clone())
            .is_ok()
    );
    for bytes in [json!([-1]), json!([256]), json!([1.5]), json!("base64")] {
        let mut bad = good.clone();
        bad["bytes"] = bytes;
        assert!(
            crate::domain::content::policy::json::from_value::<PluginFileUploadRequest>(bad)
                .is_err()
        );
    }
    let mut bad = good;
    bad["uploadUrl"] = json!("/private/attacker?grant=x");
    assert!(
        crate::domain::content::policy::json::from_value::<PluginFileUploadRequest>(bad).is_err()
    );
    assert!(
        crate::domain::content::policy::json::from_value::<PreparedFile>(
            json!({"fileId":"file-1","ready":true,
            "contentType":"image/png","sizeBytes":3,"sha256":"x"})
        )
        .is_ok()
    );
    assert!(
        crate::domain::content::policy::json::from_value::<PreparedFile>(
            json!({"fileId":"file-1","ready":"true",
            "contentType":"image/png","sizeBytes":3,"sha256":"x"})
        )
        .is_err()
    );
}
