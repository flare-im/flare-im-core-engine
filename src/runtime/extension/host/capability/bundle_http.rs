use super::*;
use crate::extension::capability::bundle::broker::http_error;
use crate::extension::capability::plugin_errors::{
    declared_reason, http_status, invalidates_catalog, machine_reason,
};
use crate::runtime::extension::bundle::http::HttpCall;
use flare_im_plugin_sdk_protocol::bridge::{
    BridgeErrorCode as Code, BridgePermission, PluginHttpError,
};
use flare_im_plugin_sdk_protocol::manifest::PluginErrorDeclaration;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const SESSION_RECOVERY_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct SessionRecovery {
    completed: AtomicU64,
    last: tokio::sync::Mutex<bool>,
}

impl CapabilityApi {
    pub(super) async fn dispatch_bundle_http(
        &self,
        call: &HttpCall<'_>,
        operation: &str,
        input: Value,
    ) -> std::result::Result<Value, PluginHttpError> {
        let scope = call.context;
        let round = self
            .bundle_session_recovery
            .completed
            .load(Ordering::Acquire);
        let previous = self.bundle_bearer_digest().await;
        let dispatch = |input| {
            self.dispatch_with(
                operation,
                input,
                scope.conversation_id.as_deref(),
                Some(&scope.app_id),
                Some(&scope.viewer),
                scope.message_id.as_deref(),
            )
        };
        let mut result = dispatch(input.clone()).await;
        let mut declarations = Arc::clone(&call.errors);
        if result.as_ref().is_err_and(session_rejected) {
            let mut closed = call.closed.clone();
            let restored = tokio::select! {
                biased;
                _ = closed.changed() => false,
                _ = self.session_guard.wait_until_session_changes(&scope.viewer) => false,
                restored = self.restore_bundle_session(scope, round, previous) => restored,
            };
            if !restored {
                return Err(http_error(Code::Unauthenticated, &call.locale));
            }
            let catalog = self
                .presentation_catalog()
                .await
                .map_err(|error| http_error(platform_code(&error), &call.locale))?;
            if call.closed.has_changed().is_err()
                || catalog.valid_until_ms <= crate::extension::capability::ui_page::now_ms()
            {
                return Err(http_error(Code::Revoked, &call.locale));
            }
            let Some(plugin) = catalog.plugins.into_iter().find(|plugin| {
                plugin.plugin_id == scope.plugin_id
                    && plugin.version == scope.plugin_version
                    && !plugin.transient_operations.contains(operation)
                    && !plugin.sealed_operations.contains_key(operation)
                    && plugin.user_http_route(operation) == Some(&call.route)
                    && plugin
                        .extensions
                        .web_bundle(&scope.bundle_id)
                        .is_some_and(|bundle| {
                            bundle.permissions.contains(&BridgePermission::PluginHttp)
                        })
            }) else {
                return Err(http_error(Code::Revoked, &call.locale));
            };
            declarations = plugin.errors.into();
            result = dispatch(input).await;
        }
        match result {
            Ok(reply) if reply.success && reply.plugin_id == scope.plugin_id => Ok(reply.data),
            Ok(_) => Err(http_error(Code::OperationFailed, &call.locale)),
            Err(error) => {
                self.after_plugin_error(&error, &scope.plugin_id).await;
                Err(page_error(&error, &declarations, &call.locale))
            }
        }
    }

    async fn bundle_bearer_digest(&self) -> Option<[u8; 32]> {
        let token = self.http.as_ref()?.current_core_bearer().await?;
        Some(Sha256::digest(token.as_bytes()).into())
    }

    async fn restore_bundle_session(
        &self,
        context: &crate::extension::capability::bundle::broker::SessionContext,
        round: u64,
        previous: Option<[u8; 32]>,
    ) -> bool {
        let recovery = &self.bundle_session_recovery;
        let mut last = recovery.last.lock().await;
        if recovery.completed.load(Ordering::Acquire) != round {
            return *last;
        }
        if self
            .bundle_bearer_digest()
            .await
            .is_some_and(|digest| Some(digest) != previous)
        {
            return true;
        }
        let Some(bus) = &self.bus else { return false };
        let request = self.plugin_host.capability_host.requests.ask(
            bus,
            "restoreSession",
            serde_json::json!({"pluginId": context.plugin_id, "userId": context.viewer}),
        );
        let accepted = crate::runtime::executor::timeout(SESSION_RECOVERY_TIMEOUT, request)
            .await
            .ok()
            .flatten()
            .is_some_and(|reply| reply.0["restored"] == true);
        *last = accepted
            && self
                .session_guard
                .ensure_unchanged(Some(&context.viewer))
                .await
                .is_ok()
            && self
                .bundle_bearer_digest()
                .await
                .is_some_and(|digest| Some(digest) != previous);
        recovery.completed.fetch_add(1, Ordering::Release);
        *last
    }
}

fn session_rejected(error: &CoreSdkError) -> bool {
    declared_reason(error).is_none()
        && (http_status(error) == Some(401)
            || matches!(
                error.code(),
                Some(
                    ErrorCode::AuthenticationFailed
                        | ErrorCode::AuthenticationExpired
                        | ErrorCode::TokenExpired
                )
            )
            || (http_status(error) == Some(403)
                && matches!(
                    machine_reason(error),
                    Some("TOKEN_REVOKED" | "SESSION_REVOKED")
                )))
}

fn platform_code(error: &CoreSdkError) -> Code {
    if session_rejected(error) {
        return Code::Unauthenticated;
    }
    if invalidates_catalog(error) {
        return Code::Revoked;
    }
    if matches!(machine_reason(error), Some("CAPABILITY_OUTCOME_UNKNOWN")) {
        return Code::OutcomeUnknown;
    }
    match (http_status(error), error.code()) {
        (Some(429), _) | (_, Some(ErrorCode::MessageRateLimitExceeded)) => Code::RateLimited,
        (Some(408 | 504), _)
        | (_, Some(ErrorCode::NetworkTimeout | ErrorCode::OperationTimeout)) => Code::Timeout,
        (Some(413), _) => Code::PayloadTooLarge,
        (Some(404), _) => Code::NotFound,
        (Some(403), _) | (_, Some(ErrorCode::PermissionDenied)) => Code::Revoked,
        (Some(400), _) | (_, Some(ErrorCode::InvalidParameter)) => Code::InvalidParams,
        (Some(422), _) => Code::OperationFailed,
        (
            _,
            Some(
                ErrorCode::NotConnected
                | ErrorCode::NetworkUnreachable
                | ErrorCode::NetworkError
                | ErrorCode::NetworkConnectionLost,
            ),
        ) => Code::Offline,
        (Some(503), _) | (_, Some(ErrorCode::ServiceUnavailable)) => Code::Unavailable,
        _ => Code::Internal,
    }
}

fn page_error(
    error: &CoreSdkError,
    errors: &[PluginErrorDeclaration],
    locale: &str,
) -> PluginHttpError {
    if let Some(reason) = declared_reason(error) {
        if let Some(declaration) = errors
            .iter()
            .find(|entry| entry.code == reason && Some(entry.status) == http_status(error))
            && let Some(declared) = PluginHttpError::declared(declaration, locale)
        {
            return declared;
        }
        return http_error(Code::OperationFailed, locale);
    }
    http_error(platform_code(error), locale)
}
