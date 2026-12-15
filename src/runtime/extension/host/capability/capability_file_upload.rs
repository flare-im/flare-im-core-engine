//! Private plugin form uploads. Grants stay in memory and never enter the
//! durable plugin command journal; business ownership remains with the plugin.
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::bundle::broker::SessionContext;
use crate::runtime::extension::host::capability::{CapabilityApi, PluginCallFuture};
use flare_im_plugin_sdk_protocol::bridge::valid_id;
use flare_im_plugin_sdk_protocol::bundle::BundleUploadSlot;
use flare_im_plugin_sdk_protocol::manifest::{ClientPlatform, UiContribution, UiContributionKind};
use flare_im_plugin_sdk_protocol::ui::{
    UiFileInput, UiFileReference, UiFileUpload, UiInput, UiInputKind, UiRenderContext,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginFileUploadPage {
    pub plugin_id: String,
    pub page: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginFileUploadRequest {
    pub page: PluginFileUploadPage,
    pub input_id: String,
    pub platform: ClientPlatform,
    #[serde(default)]
    pub locale: String,
    pub conversation_id: Option<String>,
    pub arguments: Option<Value>,
    pub data: Option<Value>,
    pub form_values: Option<Value>,
    pub file_name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub command_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreparedFile {
    file_id: String,
    #[serde(default)]
    upload_url: Option<String>,
    #[serde(default)]
    expires_at_ms: Option<i64>,
    content_type: String,
    size_bytes: u64,
    sha256: String,
    ready: bool,
}

pub(super) struct PrivateFileTransfer<'a> {
    pub plugin_id: &'a str,
    pub viewer: &'a str,
    pub conversation_id: Option<&'a str>,
    pub command_id: &'a str,
    pub file_name: &'a str,
    pub content_type: &'a str,
    pub bytes: &'a [u8],
    pub max_bytes: u64,
    pub upload: &'a UiFileUpload,
    pub bundle: Option<BundleTransferScope<'a>>,
}

pub(super) struct BundleTransferScope<'a> {
    pub context: &'a SessionContext,
    pub session_id: &'a str,
    pub slot: &'a BundleUploadSlot,
}

fn invalid() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "invalid plugin file upload")
}
fn unavailable() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::PermissionDenied,
        "plugin file upload unavailable",
    )
}
fn object(value: &Option<Value>) -> bool {
    value.as_ref().is_none_or(|v| v.is_null() || v.is_object())
}

/// The host accepts signed object uploads only on its configured origin.
fn signed_put(value: &str) -> bool {
    if value.len() > 8192 {
        return false;
    }
    let Ok(url) = flare_im_core_protocol::access::ParsedUrl::parse(value) else {
        return false;
    };
    let Some(query) = url.query() else {
        return false;
    };
    let mut algorithm = None;
    let mut signature = None;
    for (name, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
        let field = match name {
            "X-Amz-Algorithm" => &mut algorithm,
            "X-Amz-Signature" => &mut signature,
            _ => continue,
        };
        if field.replace(value).is_some() {
            return false;
        }
    }
    algorithm == Some("AWS4-HMAC-SHA256")
        && signature
            .is_some_and(|value| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn same_private_file_origin(base: &str, target: &str) -> bool {
    let (Ok(base), Ok(target)) = (
        flare_im_core_protocol::access::ParsedUrl::parse(base),
        flare_im_core_protocol::access::ParsedUrl::parse(target),
    ) else {
        return false;
    };
    matches!(base.scheme(), "http" | "https")
        && base.scheme() == target.scheme()
        && base.host_str() == target.host_str()
        && base.port() == target.port()
        && base.fragment().is_none()
        && target.fragment().is_none()
}

fn validate_upload_request(request: &PluginFileUploadRequest) -> Result<()> {
    if !valid_id(&request.page.plugin_id)
        || !valid_id(&request.page.page)
        || !valid_id(&request.input_id)
        || !valid_id(&request.command_id)
        || request.locale.len() > 64
        || request.file_name.trim().is_empty()
        || request.file_name.chars().count() > 255
        || request
            .file_name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        || request.bytes.is_empty()
        || request.bytes.len() > flare_im_plugin_sdk_protocol::ui::UI_FILE_MAX_BYTES as usize
        || !object(&request.arguments)
        || !object(&request.data)
        || !object(&request.form_values)
        || request
            .conversation_id
            .as_deref()
            .is_some_and(|v| !valid_id(v))
    {
        return Err(invalid());
    }
    Ok(())
}

fn declared_upload<'a>(
    contribution: &'a UiContribution,
    plugin: &flare_im_plugin_sdk_protocol::ui::ClientPlugin,
    request: &PluginFileUploadRequest,
) -> Result<(&'a UiFileInput, bool)> {
    let declaration = contribution
        .schema
        .inputs
        .iter()
        .find(|input| input.id == request.input_id && input.kind.is_upload())
        .ok_or_else(unavailable)?;
    let file = declaration
        .file
        .as_ref()
        .filter(|file| file.is_valid())
        .ok_or_else(unavailable)?;
    for operation in [
        &file.upload.prepare_operation,
        &file.upload.complete_operation,
    ] {
        if !crate::domain::config::model::defaults::is_under_namespace(operation, &plugin.plugin_id)
            || !plugin.operations.contains(operation)
            || plugin.query_operations.contains(operation)
        {
            return Err(unavailable());
        }
    }
    if !file.accept.contains(&request.content_type) || request.bytes.len() as u64 > file.max_bytes {
        return Err(invalid());
    }
    Ok((file, declaration.kind == UiInputKind::Document))
}

impl CapabilityApi {
    /// Upload one file of a real, visible page form. Prepare and complete are
    /// direct declared plugin commands, with the caller's stable commandId.
    /// No upload grant, bytes or intermediate reply is stored in a journal.
    // Boxed so that its future is compiled once, here, and not again in
    // each crate that awaits it.
    #[inline(never)]
    pub fn plugin_file_upload(&self, value: Value) -> PluginCallFuture<'_> {
        Box::pin(self.plugin_file_upload_now(value))
    }
    async fn plugin_file_upload_now(&self, value: Value) -> Result<Value> {
        let request: PluginFileUploadRequest =
            crate::domain::content::policy::json::from_value(value).map_err(|_| invalid())?;
        validate_upload_request(&request)?;
        self.session_guard
            .run_with_user(|viewer| async move {
                let viewer = viewer.ok_or_else(unavailable)?;
                let session = json!({"appId": self.default_app_id, "userId": viewer});
                if request
                    .data
                    .as_ref()
                    .filter(|data| !data.is_null())
                    .is_some_and(|data| data.get("_session") != Some(&session))
                {
                    return Err(unavailable());
                }
                let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
                let context = UiRenderContext {
                    app: &self.default_app_id,
                    platform: request.platform,
                    kind: UiContributionKind::Page,
                    locale: &request.locale,
                    viewer: &viewer,
                    // fetch_plugin_ui_catalog already localizes the server expiry.
                    now_ms: crate::extension::capability::ui_page::now_ms(),
                };
                let (plugin, contribution) = catalog
                    .page(&request.page.plugin_id, &request.page.page, &context)
                    .map_err(|_| unavailable())?;
                let (file, protected) = declared_upload(contribution, plugin, &request)?;
                self.check_upload_visibility(&request, contribution, file, &session)
                    .await?;
                let reference = self
                    .transfer_private_file(PrivateFileTransfer {
                        plugin_id: &request.page.plugin_id,
                        viewer: &viewer,
                        conversation_id: request.conversation_id.as_deref(),
                        command_id: &request.command_id,
                        file_name: &request.file_name,
                        content_type: &request.content_type,
                        bytes: &request.bytes,
                        max_bytes: file.max_bytes,
                        upload: &file.upload,
                        bundle: None,
                    })
                    .await?;
                self.plugin_host.uploads.record(
                    &self.default_app_id,
                    &viewer,
                    &request.page.plugin_id,
                    &reference.file_id,
                    protected,
                );
                serde_json::to_value(reference).map_err(|_| invalid())
            })
            .await
    }

    async fn check_upload_visibility(
        &self,
        request: &PluginFileUploadRequest,
        contribution: &UiContribution,
        file: &UiFileInput,
        session: &Value,
    ) -> Result<()> {
        // Re-read the authenticated page; caller data cannot replace its
        // choices/defaults, disablement, grants or current visible actions.
        let mut page_request = json!({
            "pluginId": request.page.plugin_id, "page": request.page.page,
            "platform": request.platform, "locale": request.locale,
        });
        if let Some(conversation) = &request.conversation_id {
            page_request["conversationId"] = json!(conversation);
        }
        if let Some(arguments) = &request.arguments {
            page_request["arguments"] = arguments.clone();
        }
        let view = self.plugin_page(page_request).await?;
        if view.get("available") != Some(&Value::Bool(true))
            || view.pointer("/data/_session") != Some(session)
        {
            return Err(unavailable());
        }
        let resolved: Vec<UiInput> =
            crate::domain::content::policy::json::from_value(view["inputs"].clone())
                .map_err(|_| unavailable())?;
        let form_values = request.form_values.as_ref().unwrap_or(&Value::Null);
        if form_values.as_object().is_some_and(|values| {
            values
                .keys()
                .any(|id| !resolved.iter().any(|input| &input.id == id))
        }) {
            return Err(invalid());
        }
        let visible = contribution.schema.actions.iter().any(|action| {
            if !action.form.contains(&request.input_id) {
                return false;
            }
            let offered = ["actions", "menuActions"].iter().any(|key| {
                view[*key].as_array().is_some_and(|actions| {
                    actions
                        .iter()
                        .any(|v| v["id"] == action.id && v.get("form") == Some(&json!(action.form)))
                })
            });
            let scope: Vec<&UiInput> = action
                .form
                .iter()
                .filter_map(|id| resolved.iter().find(|input| &input.id == id))
                .collect();
            offered
                && scope.len() == action.form.len()
                && flare_im_plugin_sdk_protocol::ui::validate_input_conditions(&scope).is_ok()
                && scope
                    .iter()
                    .find(|input| input.id == request.input_id)
                    .is_some_and(|input| {
                        input.file.as_ref() == Some(file)
                            && flare_im_plugin_sdk_protocol::ui::form_input_is_visible(
                                input,
                                &scope,
                                form_values,
                            )
                    })
        });
        if !visible {
            return Err(unavailable());
        }
        Ok(())
    }

    async fn check_transfer_scope(&self, scope: Option<&BundleTransferScope<'_>>) -> Result<()> {
        if let Some(scope) = scope {
            self.ensure_upload_owner(scope.context, scope.session_id, scope.slot)
                .await?;
        }
        Ok(())
    }

    pub(super) async fn transfer_private_file(
        &self,
        request: PrivateFileTransfer<'_>,
    ) -> Result<UiFileReference> {
        self.check_transfer_scope(request.bundle.as_ref()).await?;
        let sha256 = hex::encode(Sha256::digest(request.bytes));
        let prepared = self
            .dispatch(
                &request.upload.prepare_operation,
                json!({
                    "commandId": request.command_id, "purpose": request.upload.purpose,
                    "fileName": request.file_name, "contentType": request.content_type,
                    "sizeBytes": request.bytes.len(), "sha256": sha256,
                }),
                request.conversation_id,
                Some(&self.default_app_id),
                Some(request.viewer),
            )
            .await?;
        if !prepared.success
            || (request.bundle.is_some()
                && (prepared.plugin_id != request.plugin_id
                    || prepared.capability_id != request.upload.prepare_operation))
        {
            return Err(unavailable());
        }
        let prepared: PreparedFile =
            crate::domain::content::policy::json::from_value(prepared.data)
                .map_err(|_| invalid())?;
        let reference = UiFileReference {
            file_id: prepared.file_id,
        };
        if !reference.is_valid()
            || prepared.content_type != request.content_type
            || prepared.size_bytes != request.bytes.len() as u64
            || prepared.sha256 != sha256
        {
            return Err(invalid());
        }
        self.check_transfer_scope(request.bundle.as_ref()).await?;
        if prepared.ready {
            return Ok(reference);
        }
        if prepared
            .expires_at_ms
            .is_some_and(|expiry| expiry <= self.server_clock.now_ms())
        {
            return Err(unavailable());
        }
        let target = prepared
            .upload_url
            .as_deref()
            .filter(|url| signed_put(url))
            .ok_or_else(invalid)?;
        let (http, base) = self.plugin_host.file_http().ok_or_else(unavailable)?;
        if !same_private_file_origin(&base, target) {
            return Err(invalid());
        }
        http.put_private_bytes_full_url(
            target,
            request.bytes,
            request.content_type,
            request.max_bytes as usize,
        )
        .await?;
        self.check_transfer_scope(request.bundle.as_ref()).await?;
        let complete = self
            .dispatch(
                &request.upload.complete_operation,
                json!({
                    "commandId": request.command_id, "fileId": reference.file_id,
                }),
                request.conversation_id,
                Some(&self.default_app_id),
                Some(request.viewer),
            )
            .await?;
        if !complete.success
            || (request.bundle.is_some()
                && (complete.plugin_id != request.plugin_id
                    || complete.capability_id != request.upload.complete_operation))
        {
            return Err(unavailable());
        }
        let completed: UiFileReference =
            crate::domain::content::policy::json::from_value(complete.data)
                .map_err(|_| invalid())?;
        if completed != reference || !completed.is_valid() {
            return Err(invalid());
        }
        self.check_transfer_scope(request.bundle.as_ref()).await?;
        Ok(completed)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_file_upload/tests.rs"]
mod tests;

/// A displayed page's file inputs ([`crate::application::commands::PluginFileSessions`]):
/// the host maps the kit's file actions here and sends each `uploading` input.
impl CapabilityApi {
    pub fn plugin_file_session_open(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.plugin_host.file_sessions.open(request) })
    }

    pub fn plugin_file_action(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.plugin_host.file_sessions.action(request) })
    }

    pub fn plugin_file_picked(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.plugin_host.file_sessions.picked(request) })
    }

    /// Upload an `uploading` input once and answer its settled `{state}`.
    #[inline(never)]
    pub fn plugin_file_send(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move {
            let sessions = &self.plugin_host.file_sessions;
            match sessions.take_upload(request)? {
                Err(state) => Ok(state),
                Ok((session_id, upload, body)) => {
                    let answer = self.plugin_file_upload(body).await;
                    sessions.settle(&session_id, &upload, answer)
                }
            }
        })
    }

    pub fn plugin_file_session_close(&self, request: Value) -> PluginCallFuture<'_> {
        Box::pin(async move { self.plugin_host.file_sessions.close(request) })
    }
}
