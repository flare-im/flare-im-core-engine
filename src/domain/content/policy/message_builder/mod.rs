//! Input checks and request data for message drafting.

use crate::domain::content::model::message_elem::{Elem, elem_plain_text};
use crate::domain::message::model::IMMessage;
use crate::error::{CoreSdkError, ErrorCode, Result};

mod requests;
pub use requests::*;
pub fn forward_sender_name(source: &IMMessage) -> Option<String> {
    let sender_id = source.sender_id.trim();
    [
        source.sender_display_name.as_str(),
        source.sender_name.as_str(),
    ]
    .into_iter()
    .map(str::trim)
    .find(|name| !name.is_empty() && *name != sender_id)
    .map(str::to_owned)
}

pub(crate) struct ForwardDraftItem<'a> {
    pub source_message_id: &'a str,
    pub source: &'a IMMessage,
    pub sender_name: Option<String>,
    pub plain_text: String,
    pub content: &'a Elem,
}

pub(crate) fn prepare_forward(
    sources: &[IMMessage],
    merge: bool,
) -> Result<Vec<ForwardDraftItem<'_>>> {
    if sources.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "sdk.message.forward.empty_sources",
        ));
    }
    if !merge && sources.len() != 1 {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "sdk.message.forward.single_requires_one",
        ));
    }
    sources
        .iter()
        .map(|source| {
            let content = source.content.as_ref().ok_or_else(|| {
                CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "sdk.message.forward.missing_content",
                )
            })?;
            let source_message_id = if source.server_id.trim().is_empty() {
                &source.client_msg_id
            } else {
                &source.server_id
            };
            Ok(ForwardDraftItem {
                source_message_id,
                source,
                sender_name: forward_sender_name(source),
                plain_text: elem_plain_text(content),
                content,
            })
        })
        .collect()
}
