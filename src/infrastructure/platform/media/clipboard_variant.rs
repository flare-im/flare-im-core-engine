//! Fixed media gateway operations for copying a historical original.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::domain::media::ImageVariantPolicy;
use crate::domain::media::port::{ClipboardImageTicket, MessageMediaReference};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::transport::{HttpApiResponse, HttpClient};

#[derive(Serialize)]
struct VariantRequest<'a> {
    file_id: &'a str,
    conversation_id: &'a str,
    message_seq: String,
    profile: &'static str,
}

impl<'a> VariantRequest<'a> {
    fn new(file_id: &'a str, reference: &'a MessageMediaReference) -> Result<Self> {
        if file_id.is_empty()
            || file_id.len() > 128
            || file_id.trim() != file_id
            || reference.message_seq() == i64::MAX
        {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "flare.media.image_copy_variant_reference",
            ));
        }
        Ok(Self {
            file_id,
            conversation_id: reference.conversation_id(),
            message_seq: reference.message_seq().to_string(),
            profile: "IMAGE_VARIANT_CLIPBOARD_2560_V1",
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum VariantOutcome {
    Ready(ReadyVariant),
    Missing(Empty),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
struct ReadyVariant {
    url: String,
    expires_at: chrono::DateTime<chrono::Utc>,
    content_type: String,
    byte_size: String,
    width: u32,
    height: u32,
}

impl ReadyVariant {
    fn into_ticket(self) -> Result<ClipboardImageTicket> {
        let url = flare_im_core_protocol::access::ParsedUrl::parse(&self.url)
            .map_err(|_| unavailable())?;
        let byte_size = self.byte_size.parse::<usize>().map_err(|_| unavailable())?;
        if url.scheme() != "https"
            || !(1..=ImageVariantPolicy::MAX_CLIPBOARD_VARIANT_BYTES).contains(&byte_size)
            || self.content_type != "image/png"
            || self.width.min(self.height) == 0
            || self.width.max(self.height) != ImageVariantPolicy::ORIGINAL_EDGE
        {
            return Err(unavailable());
        }
        Ok(ClipboardImageTicket {
            url: self.url,
            expires_at_ms: u64::try_from(self.expires_at.timestamp_millis())
                .map_err(|_| unavailable())?,
            byte_size,
            width: self.width,
            height: self.height,
        })
    }
}

#[derive(Deserialize)]
struct Prepared {
    #[serde(default)]
    prepared: bool,
}

pub(super) async fn resolve(
    http: &HttpClient,
    file_id: &str,
    reference: &MessageMediaReference,
) -> Result<Option<ClipboardImageTicket>> {
    let request = VariantRequest::new(file_id, reference)?;
    let response = post(http, "/api/v1/medias/image-variants/resolve", &request).await?;
    match response {
        VariantOutcome::Ready(ready) => ready.into_ticket().map(Some),
        VariantOutcome::Missing(_) => Ok(None),
    }
}

pub(super) async fn prepare(
    http: &HttpClient,
    file_id: &str,
    reference: &MessageMediaReference,
) -> Result<()> {
    let request = VariantRequest::new(file_id, reference)?;
    let response: Prepared = post(http, "/api/v1/medias/image-variants/prepare", &request).await?;
    response.prepared.then_some(()).ok_or_else(unavailable)
}

pub(super) async fn read(http: &HttpClient, ticket: &ClipboardImageTicket) -> Result<Vec<u8>> {
    let (bytes, content_type) = http
        .get_private_bytes_full_url(&ticket.url, &HashMap::new(), ticket.byte_size)
        .await?;
    if content_type != "image/png" {
        return Err(crate::domain::media::copy_decode_error());
    }
    Ok(bytes)
}

async fn post<T: serde::de::DeserializeOwned>(
    http: &HttpClient,
    path: &str,
    request: &VariantRequest<'_>,
) -> Result<T> {
    let response: HttpApiResponse<T> = http.post(path, request).await.map_err(map_error)?;
    if !response.is_success() {
        return Err(unavailable());
    }
    response.data.ok_or_else(unavailable)
}

fn unavailable() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::ServiceUnavailable,
        "flare.media.image_copy_variant_unavailable",
    )
}

fn map_error(error: CoreSdkError) -> CoreSdkError {
    let Some(detail) = error.as_localized() else {
        return unavailable();
    };
    let status = detail
        .params
        .as_ref()
        .and_then(|params| params.get("httpStatus"))
        .map(String::as_str);
    let code = match status {
        Some("401" | "403") => ErrorCode::PermissionDenied,
        Some("404" | "501") => ErrorCode::OperationNotSupported,
        Some("400" | "422") => ErrorCode::MessageFormatError,
        Some("413" | "429") => ErrorCode::ResourceExhausted,
        _ => return unavailable(),
    };
    CoreSdkError::localized(
        code,
        match code {
            ErrorCode::PermissionDenied => "flare.media.image_copy_variant_denied",
            ErrorCode::MessageFormatError => "flare.media.image_copy_decode_failed",
            ErrorCode::ResourceExhausted => "flare.media.image_copy_variant_limit",
            _ => "flare.media.image_copy_variant_unavailable",
        },
    )
}
