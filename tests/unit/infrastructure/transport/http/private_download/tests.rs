use super::*;

#[test]
fn private_download_rejects_ambient_identity_headers_and_unsafe_urls() {
    for name in [
        "Authorization",
        "COOKIE",
        "Referer",
        "Origin",
        "x-user-id",
        "x-session-id",
        "x-request-id",
        "X-Forwarded-For",
        "Cache-Control",
    ] {
        let headers = HashMap::from([(name.into(), "synthetic-secret".into())]);
        let error = validate(
            "https://example.test/private?token=synthetic-url",
            &headers,
            32,
        )
        .unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::InvalidParameter));
        assert!(!error.to_string().contains("synthetic"));
    }
    for url in [
        "http://example.test/private",
        "https://user:password@example.test/private",
        "https://example.test/private#fragment",
        "file:///private",
    ] {
        assert!(validate(url, &HashMap::new(), 32).is_err());
    }
    let explicit = HashMap::from([("x-object-capability".into(), "synthetic-capability".into())]);
    for url in [
        "https://example.test/private",
        "http://127.0.0.1:7929/private",
        "http://[::1]:7929/private",
    ] {
        validate(url, &explicit, 32).unwrap();
    }
}

#[test]
fn private_download_errors_are_typed_and_never_include_remote_details() {
    assert_eq!(rejected(403).code(), Some(ErrorCode::PermissionDenied));
    for status in [301, 401, 404, 429, 500] {
        assert_eq!(rejected(status).code(), Some(ErrorCode::ServiceUnavailable));
    }
    assert_eq!(transport(true).code(), Some(ErrorCode::OperationTimeout));
    let mut bytes = vec![1, 2];
    append(&mut bytes, &[3], 3).unwrap();
    assert_eq!(
        append(&mut bytes, &[4], 3).unwrap_err().code(),
        Some(ErrorCode::ResourceExhausted)
    );
    assert_eq!(bytes, [1, 2, 3]);
}
