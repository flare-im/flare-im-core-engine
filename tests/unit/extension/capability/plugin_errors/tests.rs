use super::*;
use crate::infrastructure::transport::http::http_error_from_response_status;

fn reason_of(error: &CoreSdkError) -> (Option<ErrorCode>, String) {
    match error {
        CoreSdkError::Localized { code, reason, .. } => (Some(*code), reason.clone()),
        other => (None, other.to_string()),
    }
}

#[test]
fn plugin_failures_become_localized_keys_and_keep_their_metadata() {
    for (status, machine, key) in [
        (403, "PLUGIN_DISABLED", "sdk.plugin.disabled"),
        (
            503,
            "PLUGIN_PROJECTION_LAPSED",
            "sdk.plugin.projection_lapsed",
        ),
        (
            403,
            "PLUGIN_FEATURE_DISABLED",
            "sdk.plugin.feature_disabled",
        ),
        (404, "PLUGIN_NOT_INSTALLED", "sdk.plugin.not_installed"),
        (
            403,
            "PLUGIN_PERMISSION_DENIED",
            "sdk.plugin.permission_denied",
        ),
        (
            403,
            "PLUGIN_UNSUPPORTED_PLATFORM",
            "sdk.plugin.unsupported_platform",
        ),
        (409, "PLUGIN_CARD_UNBOUND", "sdk.plugin.card_unbound"),
        (
            403,
            "PLUGIN_CARD_PLATFORM_ONLY",
            "sdk.plugin.card_platform_only",
        ),
        (502, "PLUGIN_CARD_NOT_POSTED", "sdk.plugin.card_not_posted"),
        (
            409,
            "PLUGIN_MESSAGE_RECALLED",
            "sdk.plugin.message_recalled",
        ),
        (429, "CAPABILITY_RATE_LIMITED", "sdk.plugin.rate_limited"),
        (
            503,
            "CAPABILITY_OUTCOME_UNKNOWN",
            "sdk.plugin.outcome_unknown",
        ),
        (422, "PLUGIN_REJECTED", "sdk.plugin.rejected"),
        (422, "POLL_CLOSED", "sdk.plugin.rejected"),
    ] {
        let raw = http_error_from_response_status(
            status,
            &format!(r#"{{"code":{status},"reason":"{machine}","message":"x"}}"#),
        );
        let error = localize_plugin_error(raw);
        assert_eq!(reason_of(&error).1, key, "{machine}");
        assert_eq!(machine_reason(&error), Some(machine));
        assert!(plugin_error_keys().contains(&key));
    }
    // Not a plugin failure: untouched.
    let other = http_error_from_response_status(500, r#"{"code":500,"reason":"BOOM"}"#);
    let text = other.to_string();
    assert_eq!(localize_plugin_error(other).to_string(), text);
    let plain = CoreSdkError::system("offline");
    assert_eq!(
        localize_plugin_error(plain).to_string(),
        "系统错误: offline"
    );
}

#[test]
fn availability_failures_invalidate_the_catalog() {
    let error = |status: u16, reason: &str| {
        localize_plugin_error(http_error_from_response_status(
            status,
            &format!(r#"{{"code":1,"reason":"{reason}"}}"#),
        ))
    };
    assert!(invalidates_catalog(&error(403, "PLUGIN_DISABLED")));
    assert!(invalidates_catalog(&error(403, "PLUGIN_FEATURE_DISABLED")));
    assert!(invalidates_catalog(&error(404, "PLUGIN_NOT_INSTALLED")));
    assert!(invalidates_catalog(&error(403, "PLUGIN_PERMISSION_DENIED")));
    assert!(invalidates_catalog(&error(
        403,
        "PLUGIN_UNSUPPORTED_PLATFORM"
    )));
    assert!(!invalidates_catalog(&error(409, "PLUGIN_CARD_UNBOUND")));
    assert!(!invalidates_catalog(&error(422, "POLL_CLOSED")));
    let lapsed = error(503, "PLUGIN_PROJECTION_LAPSED");
    assert_eq!(lapsed.code(), Some(ErrorCode::ServiceUnavailable));
    assert!(lapsed.is_retryable());
    assert!(is_retryable(&lapsed));
    assert!(!invalidates_catalog(&lapsed));
    assert!(is_retryable(&error(503, "CAPABILITY_OUTCOME_UNKNOWN")));
    assert!(is_retryable(&error(429, "CAPABILITY_RATE_LIMITED")));
    assert!(is_retryable(&CoreSdkError::system("offline")));
    assert!(is_retryable(&http_error_from_response_status(502, "")));
    assert!(!is_retryable(&error(409, "PLUGIN_CARD_UNBOUND")));
    assert!(!is_retryable(&error(403, "PLUGIN_DISABLED")));
    assert!(!is_retryable(&error(403, "PLUGIN_FEATURE_DISABLED")));
    assert!(!is_retryable(&error(422, "POLL_CLOSED")));
}

#[test]
fn platform_codes_count_only_with_their_own_status() {
    let error = |status: u16, reason: &str| {
        localize_plugin_error(http_error_from_response_status(
            status,
            &format!(r#"{{"code":1,"reason":"{reason}","message":"x"}}"#),
        ))
    };
    // A plugin answering a platform code (a 422 the rewrite in Core missed): a plain
    // rejection. It never says "rolled back", never drops the catalog, never retries.
    for code in [
        "PLUGIN_CARD_NOT_POSTED",
        "PLUGIN_DISABLED",
        "PLUGIN_PROJECTION_LAPSED",
        "PLUGIN_FEATURE_DISABLED",
        "PLUGIN_NOT_INSTALLED",
        "PLUGIN_CARD_UNBOUND",
        "PLUGIN_SOMETHING_NEW",
        "CAPABILITY_OUTCOME_UNKNOWN",
        "CAPABILITY_RATE_LIMITED",
    ] {
        let rejected = error(422, code);
        assert_eq!(reason_of(&rejected).1, PLUGIN_REJECTED_KEY, "{code}");
        assert_eq!(machine_reason(&rejected), Some(PLUGIN_REJECTED), "{code}");
        assert!(!invalidates_catalog(&rejected), "{code}");
        assert!(!is_retryable(&rejected), "{code}");
    }
    // A platform code under another platform code's status: not interpreted at all.
    for (status, code) in [
        (409, "PLUGIN_DISABLED"),
        (403, "PLUGIN_PROJECTION_LAPSED"),
        (409, "PLUGIN_FEATURE_DISABLED"),
        (403, "PLUGIN_CARD_NOT_POSTED"),
        (404, "PLUGIN_CARD_UNBOUND"),
        (403, "CAPABILITY_OUTCOME_UNKNOWN"),
    ] {
        let raw = error(status, code);
        assert!(
            !reason_of(&raw).1.starts_with("sdk.plugin."),
            "{status} {code}"
        );
        assert!(!invalidates_catalog(&raw), "{status} {code}");
        assert!(!is_retryable(&raw), "{status} {code}");
    }
    // Server-side statuses stay retryable whatever reason they carry.
    assert!(is_retryable(&error(503, "PLUGIN_CARD_UNBOUND")));
    // The plugin's own codes keep their machine reason for the contract's table.
    assert_eq!(
        machine_reason(&error(422, "POLL_CLOSED")),
        Some("POLL_CLOSED")
    );
    // Every key once.
    let keys = plugin_error_keys();
    let unique: std::collections::BTreeSet<_> = keys.iter().collect();
    assert_eq!(unique.len(), keys.len());
}
