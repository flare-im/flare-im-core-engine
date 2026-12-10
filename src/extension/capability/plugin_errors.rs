//! Plugin call failures as localized keys.
//!
//! Core answers a failed plugin call with an HTTP status and a machine reason
//! (`PLUGIN_DISABLED`, …; see `http_error_from_response_status`). Hosts never
//! show those codes: the SDK turns each into one `sdk.plugin.*` key, the
//! `reason` of the returned [`CoreSdkError::Localized`], and keeps the metadata
//! (`httpStatus`, `remoteCode`, `machineReason`) in its params. A plugin's own
//! business rejection (HTTP 422, reason = the plugin's error code) becomes
//! `sdk.plugin.rejected` with the plugin code in `machineReason`, for the
//! plugin contract's own error table.
//!
//! A platform code means what it says only with the HTTP status Core answers
//! it with ([`PLUGIN_ERROR_KEYS`]). The `PLUGIN_` and `CAPABILITY_` prefixes are
//! the platform's: a plugin answering such a code (Core rewrites it to
//! `PLUGIN_REJECTED`) never reads as a platform answer here either. Under 422
//! it is a plain rejection whose `machineReason` becomes `PLUGIN_REJECTED`, so
//! a plugin cannot make a client say the card was rolled back or drop its
//! catalog; under any other status it is not interpreted at all.
use crate::error::{CoreSdkError, ErrorCode};

/// Localized keys of plugin failures, by machine reason and the HTTP status
/// Core answers it with. Apps translate the keys; the list is part of the
/// client contract.
pub const PLUGIN_ERROR_KEYS: &[(&str, u16, ErrorCode, &str)] = &[
    (
        "PLUGIN_DISABLED",
        403,
        ErrorCode::PermissionDenied,
        "sdk.plugin.disabled",
    ),
    (
        "PLUGIN_PROJECTION_LAPSED",
        503,
        ErrorCode::ServiceUnavailable,
        PLUGIN_PROJECTION_LAPSED_KEY,
    ),
    (
        "PLUGIN_FEATURE_DISABLED",
        403,
        ErrorCode::PermissionDenied,
        "sdk.plugin.feature_disabled",
    ),
    (
        "PLUGIN_NOT_INSTALLED",
        404,
        ErrorCode::OperationNotSupported,
        "sdk.plugin.not_installed",
    ),
    (
        "PLUGIN_PERMISSION_DENIED",
        403,
        ErrorCode::PermissionDenied,
        "sdk.plugin.permission_denied",
    ),
    (
        "PLUGIN_UNSUPPORTED_PLATFORM",
        403,
        ErrorCode::OperationNotSupported,
        "sdk.plugin.unsupported_platform",
    ),
    (
        "PLUGIN_CARD_UNBOUND",
        409,
        ErrorCode::PermissionDenied,
        "sdk.plugin.card_unbound",
    ),
    (
        "PLUGIN_CARD_PLATFORM_ONLY",
        403,
        ErrorCode::PermissionDenied,
        "sdk.plugin.card_platform_only",
    ),
    (
        "PLUGIN_CARD_NOT_POSTED",
        502,
        ErrorCode::MessageSendFailed,
        "sdk.plugin.card_not_posted",
    ),
    (
        "PLUGIN_MESSAGE_RECALLED",
        409,
        ErrorCode::MessageNotFound,
        "sdk.plugin.message_recalled",
    ),
    (
        PLUGIN_REJECTED,
        422,
        ErrorCode::OperationFailed,
        PLUGIN_REJECTED_KEY,
    ),
    (
        "CAPABILITY_RATE_LIMITED",
        429,
        ErrorCode::MessageRateLimitExceeded,
        "sdk.plugin.rate_limited",
    ),
    (
        "CAPABILITY_OUTCOME_UNKNOWN",
        503,
        ErrorCode::OperationTimeout,
        "sdk.plugin.outcome_unknown",
    ),
];
/// A plugin rejection without a code of its own, or with a code in the
/// platform's namespace (rewritten by Core, and by [`localize_plugin_error`]).
pub const PLUGIN_REJECTED: &str = "PLUGIN_REJECTED";
/// A plugin's own business rejection (HTTP 422).
pub const PLUGIN_REJECTED_KEY: &str = "sdk.plugin.rejected";
/// The card or action is not (or no longer) offered by the catalog.
pub const PLUGIN_UI_ACTION_UNAVAILABLE_KEY: &str = "sdk.plugin.ui_action_unavailable";
/// The plugin authorization projection lease has expired.
pub const PLUGIN_PROJECTION_LAPSED_KEY: &str = "sdk.plugin.projection_lapsed";
/// The plugin catalog could not be read.
pub const PLUGIN_CATALOG_UNREACHABLE_KEY: &str = "sdk.plugin.catalog_unreachable";

/// Every localized key the SDK reports for plugin calls, for apps' string
/// tables: the [`PLUGIN_ERROR_KEYS`] and the local ones.
pub fn plugin_error_keys() -> Vec<&'static str> {
    PLUGIN_ERROR_KEYS
        .iter()
        .map(|(_, _, _, key)| *key)
        .chain([
            PLUGIN_UI_ACTION_UNAVAILABLE_KEY,
            PLUGIN_CATALOG_UNREACHABLE_KEY,
            "sdk.plugin.invalid_ui_request",
            "sdk.plugin.invalid_message_state",
        ])
        .collect()
}

/// The machine reason Core gave for a failed call, if any.
pub fn machine_reason(error: &CoreSdkError) -> Option<&str> {
    match error {
        CoreSdkError::Localized {
            params: Some(params),
            ..
        } => params.get("machineReason").map(String::as_str),
        _ => None,
    }
}

/// The plugin's own code of a business rejection. Core sends declared
/// errors with their declared HTTP status. Generic refusals carry no
/// plugin-owned error code.
pub fn plugin_rejection_code(error: &CoreSdkError) -> Option<&str> {
    if let Some(code) = declared_reason(error).filter(|code| code.starts_with("plugin.")) {
        return Some(code);
    }
    match error {
        CoreSdkError::Localized { reason, .. } if reason == PLUGIN_REJECTED_KEY => {
            machine_reason(error).filter(|code| *code != PLUGIN_REJECTED)
        }
        _ => None,
    }
}

pub(crate) fn http_status(error: &CoreSdkError) -> Option<u16> {
    match error {
        CoreSdkError::Localized {
            params: Some(params),
            ..
        } => params.get("httpStatus").and_then(|s| s.parse().ok()),
        _ => None,
    }
}

pub(crate) fn declared_reason(error: &CoreSdkError) -> Option<&str> {
    match error {
        CoreSdkError::Localized {
            params: Some(params),
            ..
        } => params.get("pluginReason").map(String::as_str),
        _ => None,
    }
}

/// Codes only the platform answers with.
fn is_platform_namespace(code: &str) -> bool {
    code.starts_with("PLUGIN_") || code.starts_with("CAPABILITY_")
}

/// The platform answer of `error`: its row of [`PLUGIN_ERROR_KEYS`] when the
/// machine reason came with the HTTP status Core answers it with.
fn platform_answer(
    error: &CoreSdkError,
) -> Option<&'static (&'static str, u16, ErrorCode, &'static str)> {
    let reason = machine_reason(error)?;
    let status = http_status(error)?;
    PLUGIN_ERROR_KEYS
        .iter()
        .find(|(code, expected, _, _)| *code == reason && *expected == status)
}

/// `error` with a plugin failure turned into its localized key; any other
/// error unchanged.
pub fn localize_plugin_error(error: CoreSdkError) -> CoreSdkError {
    let (code, key, rejected_as_platform) = match platform_answer(&error) {
        Some((_, _, code, key)) => (*code, *key, false),
        None => match (machine_reason(&error), http_status(&error)) {
            (Some(reason), Some(422)) => (
                ErrorCode::OperationFailed,
                PLUGIN_REJECTED_KEY,
                is_platform_namespace(reason),
            ),
            _ => return error,
        },
    };
    match error {
        CoreSdkError::Localized {
            reason,
            details,
            mut params,
            timestamp,
            ..
        } => {
            if rejected_as_platform && let Some(params) = params.as_mut() {
                params.insert("machineReason".to_owned(), PLUGIN_REJECTED.to_owned());
            }
            CoreSdkError::Localized {
                code,
                reason: key.to_owned(),
                // The transport's diagnostic text stays available, never as the shown text.
                details: details.or(Some(reason)),
                params,
                timestamp,
            }
        }
        other => other,
    }
}

/// Failures that mean the viewer's catalog is out of date: the plugin or the
/// feature the call belongs to was disabled, the plugin was uninstalled, or is
/// no longer allowed here.
pub fn invalidates_catalog(error: &CoreSdkError) -> bool {
    matches!(
        platform_answer(error).map(|(code, _, _, _)| *code),
        Some(
            "PLUGIN_DISABLED"
                | "PLUGIN_FEATURE_DISABLED"
                | "PLUGIN_NOT_INSTALLED"
                | "PLUGIN_PERMISSION_DENIED"
                | "PLUGIN_UNSUPPORTED_PLATFORM"
        )
    )
}

/// Whether a background call (a card's viewer layer) is worth retrying after
/// a backoff: transport failures, timeouts with an unknown outcome, rate
/// limits and server errors. A plugin's or Core's definite answer (a disabled
/// plugin or feature, not installed, no permission, unbound card, a business
/// rejection) is not.
pub fn is_retryable(error: &CoreSdkError) -> bool {
    match platform_answer(error).map(|(code, _, _, _)| *code) {
        Some(
            "PLUGIN_PROJECTION_LAPSED" | "CAPABILITY_OUTCOME_UNKNOWN" | "CAPABILITY_RATE_LIMITED",
        ) => true,
        Some(_) => false,
        None => http_status(error).is_none_or(|status| status >= 500 || status == 429),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/extension/capability/plugin_errors/tests.rs"]
mod tests;
