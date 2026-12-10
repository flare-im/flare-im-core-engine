use flare_im_plugin_sdk_protocol::bridge::{
    BridgeDocumentCaptureParams, BridgeError, BridgeErrorCode, BridgeUploadResult,
};
use flare_im_plugin_sdk_protocol::bundle::BundleUploadSlot;
use flare_im_plugin_sdk_protocol::ui::{
    ClientPlugin, DocumentCaptureParams, NativeCapability, NativeParams, UiDocumentSide,
};
use serde_json::{Value, json};

use super::CapabilityApi;
use super::file_upload::{BundleTransferScope, PrivateFileTransfer, same_private_file_origin};
use crate::application::commands::extension::capability_host::{
    CapabilityHostAnswer, CapturedFile, DocumentCapturePrompt, FilePickPrompt, jpeg_is_stripped,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::bundle::broker::{SessionContext, bridge_error_of};
use crate::extension::capability::plugin_errors::http_status;
use crate::runtime::extension::bundle::{MAX_BUNDLE_MEDIA_BYTES, offered_entry};
use crate::runtime::extension::host::capability_host::ProtectedImage;

fn denied() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::PermissionDenied, "sdk.plugin.upload_slot_denied")
}

fn unavailable() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::OperationNotSupported,
        "sdk.plugin.upload_slot_unavailable",
    )
}

fn invalid_file() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "invalid plugin file upload")
}

fn sniff_upload(bytes: &[u8]) -> Option<infer::Type> {
    let kind = infer::get(bytes)?;
    let valid = match kind.mime_type() {
        "application/pdf" => {
            bytes.starts_with(b"%PDF-") && bytes.trim_ascii_end().ends_with(b"%%EOF")
        }
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        _ => true,
    };
    valid.then_some(kind)
}

fn validate_file(
    slot: &BundleUploadSlot,
    name: NativeCapability,
    file: &CapturedFile,
) -> Result<&'static str> {
    let detected = sniff_upload(&file.bytes).ok_or_else(invalid_file)?;
    let mime = detected.mime_type();
    let extension_matches = std::path::Path::new(&file.file_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .is_none_or(|extension| {
            let extension = match extension.as_str() {
                "jpeg" | "jpe" => "jpg",
                extension => extension,
            };
            !infer::is_supported(extension) || extension == detected.extension()
        });
    if file.bytes.len() as u64 > slot.max_bytes
        || !slot.accept.iter().any(|value| value == mime)
        || (!file.content_type.is_empty()
            && file.content_type != "application/octet-stream"
            && file.content_type != mime)
        || !extension_matches
        || file.file_name.trim().is_empty()
        || file.file_name.chars().count() > 255
        || file
            .file_name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        || (name == NativeCapability::DocumentCapture
            && (mime != "image/jpeg" || !jpeg_is_stripped(&file.bytes)))
    {
        return Err(invalid_file());
    }
    Ok(mime)
}

impl CapabilityApi {
    pub(super) async fn run_bundle_upload(
        &self,
        context: &SessionContext,
        session_id: &str,
        name: NativeCapability,
        params: BridgeDocumentCaptureParams,
    ) -> std::result::Result<Value, BridgeError> {
        self.session_guard
            .run(self.bundle_upload_now(context, session_id, name, params))
            .await
            .map_err(|error| bridge_error_of(&error))
            .and_then(|outcome| match outcome {
                Some(result) => serde_json::to_value(result)
                    .map_err(|_| BridgeError::new(BridgeErrorCode::Internal)),
                None => Err(BridgeError::new(BridgeErrorCode::Cancelled)),
            })
    }

    async fn bundle_upload_now(
        &self,
        context: &SessionContext,
        session_id: &str,
        name: NativeCapability,
        params: BridgeDocumentCaptureParams,
    ) -> Result<Option<BridgeUploadResult>> {
        let slot = self.bundle_slot(context, session_id, &params.upload)?;
        if !slot.accepts_capability(name) {
            return Err(denied());
        }
        if !self.plugin_client().native.contains(&name) {
            return Err(unavailable());
        }
        let plugin = self.active_slot_plugin(context, session_id, &slot).await?;
        if !plugin.extensions.native_capabilities.contains(&name)
            || [
                &slot.upload.prepare_operation,
                &slot.upload.complete_operation,
            ]
            .iter()
            .any(|&op| {
                !plugin.operations.contains(op)
                    || plugin.query_operations.contains(op)
                    || plugin.sealed_operations.contains_key(op)
            })
        {
            return Err(denied());
        }
        let host = self.capability_host().ok_or_else(unavailable)?;
        let document = (name == NativeCapability::DocumentCapture).then(|| {
            NativeParams::DocumentCapture(DocumentCaptureParams {
                side: params.side.unwrap_or(UiDocumentSide::Front),
            })
        });
        if !self
            .ensure_consent(
                host.as_ref(),
                &context.viewer,
                &plugin,
                name,
                document.as_ref(),
            )
            .await?
        {
            return Ok(None);
        }
        self.ensure_upload_owner(context, session_id, &slot).await?;
        let answer = if let Some(NativeParams::DocumentCapture(document)) = document {
            host.capture_document(DocumentCapturePrompt {
                plugin_id: context.plugin_id.clone(),
                side: document.side,
                accept: vec!["image/jpeg".to_owned()],
                max_bytes: slot.max_bytes,
            })
            .await
        } else {
            host.pick_file(FilePickPrompt {
                plugin_id: context.plugin_id.clone(),
                capability: name,
                accept: slot.accept.clone(),
                max_bytes: slot.max_bytes,
            })
            .await
        };
        let file = match answer {
            CapabilityHostAnswer::Done(file) => file,
            CapabilityHostAnswer::Cancelled => return Ok(None),
            CapabilityHostAnswer::Unavailable => return Err(unavailable()),
        };
        let current = self.active_slot_plugin(context, session_id, &slot).await?;
        if current.grant_revision != plugin.grant_revision {
            return Err(denied());
        }
        let content_type = validate_file(&slot, name, &file)?;
        let command_id = format!("capability-{}", uuid::Uuid::new_v4());
        let reference = self
            .transfer_private_file(PrivateFileTransfer {
                plugin_id: &context.plugin_id,
                viewer: &context.viewer,
                conversation_id: context.conversation_id.as_deref(),
                command_id: &command_id,
                file_name: &file.file_name,
                content_type,
                bytes: &file.bytes,
                max_bytes: slot.max_bytes,
                upload: &slot.upload,
                bundle: Some(BundleTransferScope {
                    context,
                    session_id,
                    slot: &slot,
                }),
            })
            .await?;
        if !self.plugin_host.uploads.record_slot(
            context,
            &slot.id,
            &reference.file_id,
            slot.protected,
        ) {
            return Err(denied());
        }
        Ok(Some(BridgeUploadResult {
            file_id: reference.file_id,
            content_type: content_type.to_owned(),
            size: file.bytes.len() as u64,
        }))
    }

    fn bundle_slot(
        &self,
        context: &SessionContext,
        session_id: &str,
        id: &str,
    ) -> Result<BundleUploadSlot> {
        self.plugin_host
            .bundles
            .sessions
            .with(session_id, |session| {
                if session.revoked().is_some() || session.context != *context {
                    return None;
                }
                session
                    .grant
                    .uploads
                    .iter()
                    .find(|slot| slot.id == id)
                    .cloned()
            })
            .flatten()
            .ok_or_else(denied)
    }

    pub(super) async fn ensure_upload_owner(
        &self,
        context: &SessionContext,
        session_id: &str,
        slot: &BundleUploadSlot,
    ) -> Result<()> {
        if context.app_id != self.default_app_id
            || self.bundle_slot(context, session_id, &slot.id)? != *slot
        {
            return Err(denied());
        }
        self.session_guard
            .ensure_unchanged(Some(&context.viewer))
            .await
            .map_err(|_| denied())
    }

    async fn active_slot_plugin(
        &self,
        context: &SessionContext,
        session_id: &str,
        slot: &BundleUploadSlot,
    ) -> Result<ClientPlugin> {
        self.ensure_upload_owner(context, session_id, slot).await?;
        let (_, catalog) = self.fetch_plugin_ui_catalog().await?;
        let (plugin, _, entry) =
            offered_entry(&catalog, &context.plugin_id, &context.contribution_id)
                .ok_or_else(denied)?;
        if catalog.app_id != context.app_id
            || catalog.valid_until_ms <= crate::extension::capability::ui_page::now_ms()
            || plugin.version != context.plugin_version
            || entry.id != context.bundle_id
            || entry.sha256 != context.sha256
            || !entry.uploads.contains(slot)
        {
            return Err(denied());
        }
        self.ensure_upload_owner(context, session_id, slot).await?;
        Ok(plugin.clone())
    }

    pub(super) async fn read_bundle_upload(
        &self,
        context: &SessionContext,
        session_id: &str,
        file_id: &str,
        slot_id: &str,
    ) -> Result<(Vec<u8>, String)> {
        let slot = self.bundle_slot(context, session_id, slot_id)?;
        if slot.protected
            || self
                .plugin_host
                .uploads
                .readable_slot(context, file_id)
                .as_deref()
                != Some(slot_id)
        {
            return Err(denied());
        }
        let limit = MAX_BUNDLE_MEDIA_BYTES.min(slot.max_bytes as usize);
        let bytes = self
            .download_slot_file(context, session_id, file_id, &slot, limit)
            .await?;
        let kind = sniff_upload(&bytes).ok_or_else(denied)?;
        if !slot
            .accept
            .iter()
            .any(|accepted| accepted == kind.mime_type())
        {
            return Err(denied());
        }
        Ok((bytes, kind.mime_type().to_owned()))
    }

    pub(super) async fn read_protected_slot(
        &self,
        context: &SessionContext,
        session_id: &str,
        file_id: &str,
        slot_id: &str,
    ) -> Result<ProtectedImage> {
        let slot = self.bundle_slot(context, session_id, slot_id)?;
        if !slot.protected {
            return Err(denied());
        }
        let bytes = zeroize::Zeroizing::new(
            self.download_slot_file(
                context,
                session_id,
                file_id,
                &slot,
                flare_im_plugin_sdk_protocol::ui::UI_FILE_MAX_BYTES as usize,
            )
            .await?,
        );
        let content_type = sniff_upload(&bytes)
            .map(|kind| kind.mime_type())
            .filter(|mime| mime.starts_with("image/"))
            .ok_or_else(unavailable)?;
        Ok(ProtectedImage {
            bytes,
            content_type,
        })
    }

    async fn download_slot_file(
        &self,
        context: &SessionContext,
        session_id: &str,
        file_id: &str,
        slot: &BundleUploadSlot,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let plugin = self.active_slot_plugin(context, session_id, slot).await?;
        if !crate::domain::config::model::defaults::is_under_namespace(
            &slot.read_operation,
            &context.plugin_id,
        ) || !plugin.operations.contains(&slot.read_operation)
            || !plugin.query_operations.contains(&slot.read_operation)
        {
            return Err(denied());
        }
        let response = self
            .dispatch(
                &slot.read_operation,
                json!({"fileId": file_id}),
                context.conversation_id.as_deref(),
                Some(&context.app_id),
                Some(&context.viewer),
            )
            .await
            .map_err(|error| {
                // Owner-scoped reads give the bundle one refusal for missing and forbidden files.
                if matches!(http_status(&error), Some(401 | 403 | 404 | 422)) {
                    denied()
                } else {
                    error
                }
            })?;
        if !response.success
            || response.capability_id != slot.read_operation
            || response.plugin_id != context.plugin_id
        {
            return Err(denied());
        }
        let url = response
            .data
            .get("readUrl")
            .and_then(Value::as_str)
            .ok_or_else(unavailable)?;
        let http = self.plugin_host.file_http().ok_or_else(unavailable)?;
        let base = http.url_for("/").await?;
        self.ensure_upload_owner(context, session_id, slot).await?;
        if !same_private_file_origin(&base, url) {
            return Err(denied());
        }
        let (bytes, _) = http
            .get_private_bytes_full_url(url, &Default::default(), limit)
            .await?;
        self.ensure_upload_owner(context, session_id, slot).await?;
        Ok(bytes)
    }
}
