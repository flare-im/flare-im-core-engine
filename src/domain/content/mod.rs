//! Message content construction, decoding, preview, and rich document support.

pub(crate) mod model;
pub(crate) mod policy;

pub use crate::domain::content::model::mention::{
    MentionCandidate, ParsedMentions, mentions_from_content, parse_mentions,
};
pub(crate) use crate::domain::content::model::mention::{TextMention, resolve_mentions};
pub use crate::domain::content::model::message_elem::{
    Elem, MessagePreviewElem, decoded_content_to_elem,
};
pub use crate::domain::content::policy::builder::{
    BuiltContent, ContentBuilder, DEFAULT_STICKER_DISPLAY_SIDE,
};
pub use crate::domain::content::policy::decoder::{
    DecodedContent, decode_content, decode_content_bytes,
};
pub use crate::domain::content::policy::message_builder::{
    BuildCardRequest, BuildLinkCardRequest, BuildLocationRequest, BuildMiniProgramRequest,
    BuildRichDocRequest, BuildScheduleRequest, BuildStickerRequest,
};
pub use crate::domain::content::policy::preview_storage::PreviewStoragePayload;
pub use crate::domain::content::policy::rich_doc_v2::{
    NormalizeOutput, RichDocDerived, RichDocV2Error, derive_from_json_str, derive_from_value,
    normalize_from_doc_json, normalize_from_html, normalize_from_markdown, validate_doc_json,
};
