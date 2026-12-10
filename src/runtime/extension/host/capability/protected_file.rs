use serde_json::{Value, json};

use super::CapabilityApi;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::session::ClientRuntime;

fn rejected() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::PermissionDenied,
        "sdk.plugin.protected_file_not_found",
    )
}

fn unknown_request() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        "sdk.plugin.capability_request_unknown",
    )
}

impl ClientRuntime {
    pub(crate) async fn read_plugin_protected_file(&self, request: Value) -> Result<Value> {
        let mut fields = flare_im_plugin_sdk_protocol::fields::Fields::new(request, &["requestId"])
            .ok_or_else(unknown_request)?;
        let request_id = fields
            .take("requestId")
            .and_then(|id| id.as_u64())
            .filter(|id| *id != 0)
            .ok_or_else(unknown_request)?;
        self.connected_apis_sync()?
            .capability_api
            .read_protected_file(request_id)
            .await
    }
}

impl CapabilityApi {
    pub(super) async fn read_protected_file(&self, request_id: u64) -> Result<Value> {
        self.session_guard
            .run(async {
                let read = self.plugin_host.capability_host.requests.protected_read(request_id)
                    .ok_or_else(unknown_request)?;
                if read.context.app_id != self.default_app_id {
                    return Err(rejected());
                }
                self.session_guard
                    .ensure_unchanged(Some(&read.context.viewer))
                    .await
                    .map_err(|_| rejected())?;
                if !self.plugin_host.bundles.sessions
                    .with(&read.session_id, |session| {
                        session.revoked().is_none() && session.context == read.context
                    })
                    .unwrap_or(false)
                    || self.plugin_host.capability_host.requests.protected_read(request_id).is_none()
                {
                    return Err(unknown_request());
                }
                Ok(json!({"contentType": read.image.content_type, "bytes": read.image.bytes.as_slice()}))
            })
            .await
    }
}
