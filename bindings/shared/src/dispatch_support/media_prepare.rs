use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flare_im_core_engine::client::api::{
    AttachmentCandidate, AttachmentMessageKind, AttachmentPlan, AttachmentSource,
    CopyableImageRequest, CopyableImageResponse, MAX_ATTACHMENT_HEADER_BYTES,
    PlanAttachmentsRequest,
};
use flare_im_core_engine::serde::{self, Deserialize, Serialize};
use flare_im_core_engine::{CoreSdkError, Result};

use super::json;
use crate::{BindingResponse, binding_invalid_parameter};

#[derive(Deserialize)]
#[serde(crate = "serde", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PlanAttachmentsRequestWire {
    candidates: Vec<AttachmentCandidateWire>,
}

#[derive(Deserialize)]
#[serde(crate = "serde", rename_all = "camelCase", deny_unknown_fields)]
struct AttachmentCandidateWire {
    name: String,
    #[serde(default)]
    mime_type: Option<String>,
    size_bytes: u64,
    header_base64: String,
    source: AttachmentSourceWire,
}

#[derive(Deserialize)]
#[serde(crate = "serde", rename_all = "camelCase")]
enum AttachmentSourceWire {
    Paste,
    Drop,
    Selection,
}

impl TryFrom<PlanAttachmentsRequestWire> for PlanAttachmentsRequest {
    type Error = CoreSdkError;

    fn try_from(wire: PlanAttachmentsRequestWire) -> Result<Self> {
        Ok(Self {
            candidates: wire
                .candidates
                .into_iter()
                .map(AttachmentCandidate::try_from)
                .collect::<Result<_>>()?,
        })
    }
}

impl TryFrom<AttachmentCandidateWire> for AttachmentCandidate {
    type Error = CoreSdkError;

    fn try_from(wire: AttachmentCandidateWire) -> Result<Self> {
        if wire.header_base64.len() > MAX_ATTACHMENT_HEADER_BYTES.div_ceil(3) * 4 {
            return Err(binding_invalid_parameter(
                "headerBase64 exceeds the supported prefix",
            ));
        }
        if wire.size_bytes > (1_u64 << 53) - 1 {
            return Err(binding_invalid_parameter(
                "sizeBytes must be a safe JSON integer",
            ));
        }
        let header = STANDARD
            .decode(wire.header_base64)
            .map_err(|_| binding_invalid_parameter("headerBase64 is not valid base64"))?;
        if header.len() > MAX_ATTACHMENT_HEADER_BYTES
            || u64::try_from(header.len()).is_ok_and(|len| len > wire.size_bytes)
        {
            return Err(binding_invalid_parameter(
                "headerBase64 exceeds the available prefix",
            ));
        }
        Ok(Self {
            name: wire.name,
            mime_type: wire.mime_type,
            size_bytes: wire.size_bytes,
            header,
            source: match wire.source {
                AttachmentSourceWire::Paste => AttachmentSource::Paste,
                AttachmentSourceWire::Drop => AttachmentSource::Drop,
                AttachmentSourceWire::Selection => AttachmentSource::Selection,
            },
        })
    }
}

#[derive(Deserialize)]
#[serde(crate = "serde", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CopyableImageRequestWire {
    message_id: String,
    #[serde(default)]
    image_index: Option<u32>,
    #[serde(default)]
    quoted: bool,
}

impl TryFrom<CopyableImageRequestWire> for CopyableImageRequest {
    type Error = CoreSdkError;

    fn try_from(wire: CopyableImageRequestWire) -> Result<Self> {
        if wire.message_id.trim().is_empty() || wire.message_id.len() > 128 {
            return Err(binding_invalid_parameter(
                "messageId must contain 1 to 128 bytes",
            ));
        }
        Ok(Self {
            message_id: wire.message_id,
            image_index: wire.image_index,
            quoted: wire.quoted,
        })
    }
}

#[derive(Serialize)]
#[serde(crate = "serde", rename_all = "camelCase")]
struct AttachmentPlanWire {
    album: Vec<u32>,
    messages: Vec<AttachmentMessageWire>,
    rejected: Vec<AttachmentRejectionWire>,
}

#[derive(Serialize)]
#[serde(crate = "serde", rename_all = "camelCase")]
struct AttachmentMessageWire {
    index: u32,
    kind: &'static str,
}

#[derive(Serialize)]
#[serde(crate = "serde", rename_all = "camelCase")]
struct AttachmentRejectionWire {
    index: u32,
    reason_code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<u32>,
}

impl From<AttachmentPlan> for AttachmentPlanWire {
    fn from(plan: AttachmentPlan) -> Self {
        Self {
            album: plan.album,
            messages: plan
                .messages
                .into_iter()
                .map(|item| AttachmentMessageWire {
                    index: item.index,
                    kind: match item.kind {
                        AttachmentMessageKind::Video => "video",
                        AttachmentMessageKind::File => "file",
                    },
                })
                .collect(),
            rejected: plan
                .rejected
                .into_iter()
                .map(|item| AttachmentRejectionWire {
                    index: item.index,
                    reason_code: item.reason_code.as_str(),
                    limit: item.limit,
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
#[serde(crate = "serde", rename_all = "camelCase")]
struct CopyableImageResponseWire {
    png_base64: String,
    width: u32,
    height: u32,
}

impl From<CopyableImageResponse> for CopyableImageResponseWire {
    fn from(image: CopyableImageResponse) -> Self {
        Self {
            png_base64: STANDARD.encode(image.bytes),
            width: image.width,
            height: image.height,
        }
    }
}

pub(crate) fn json_attachment_plan(plan: AttachmentPlan) -> Result<BindingResponse> {
    json(AttachmentPlanWire::from(plan))
}

pub(crate) fn json_copyable_image(image: CopyableImageResponse) -> Result<BindingResponse> {
    json(CopyableImageResponseWire::from(image))
}
